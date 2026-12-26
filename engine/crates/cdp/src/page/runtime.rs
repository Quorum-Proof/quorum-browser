//! Runtime domain. Remote objects live in a table inside the page (see js/helper.js); the
//! server only ever holds their ids. Awaited promises are polled while idle so one slow
//! promise never blocks other calls to the same page.
use super::*;

impl PageThread {
    pub(super) fn runtime_call(&mut self, sid: &str, method: &str, p: &J) -> Reply {
        let r = match method {
            "Runtime.enable" => {
                if let Some(s) = self.sessions.get_mut(sid) { s.runtime = true; }
                for c in self.contexts.clone() {
                    let j = self.ctx_json(&c);
                    self.emit_to(sid, "Runtime.executionContextCreated", json!({"context": j}));
                }
                self.announce_child_contexts(sid);
                Ok(json!({}))
            }
            "Runtime.disable" => { if let Some(s) = self.sessions.get_mut(sid) { s.runtime = false; } Ok(json!({})) }
            "Runtime.runIfWaitingForDebugger" | "Runtime.discardConsoleEntries" => Ok(json!({})),
            "Runtime.evaluate" => return self.evaluate(sid, p),
            "Runtime.callFunctionOn" => return self.call_function_on(sid, p),
            "Runtime.awaitPromise" => {
                let Some(id) = p_str(p, "promiseObjectId") else { return Reply::Now(Err(CdpError::invalid("Invalid parameters: promiseObjectId"))) };
                let q = json!({"functionDeclaration": "function(){return this}", "objectId": id, "awaitPromise": true,
                    "returnByValue": p_bool(p, "returnByValue")});
                return self.call_function_on(sid, &q);
            }
            "Runtime.getProperties" => {
                let id = match need_str(p, "objectId") { Ok(i) => i.to_string(), Err(e) => return Reply::Now(Err(e)) };
                self.check_object(&id).and_then(|_| self.helper_json("props", &[script::lit(&id), p_bool(p, "ownProperties").to_string(), p_bool(p, "accessorPropertiesOnly").to_string()]))
                    .map(|mut j| { j["internalProperties"] = json!([]); j })
            }
            "Runtime.releaseObject" => {
                let id = match need_str(p, "objectId") { Ok(i) => i.to_string(), Err(e) => return Reply::Now(Err(e)) };
                if id.rsplit_once('.').map(|(t, _)| t) != Some(self.token.as_str()) { Ok(json!({})) }
                else { self.helper("release", &[script::lit(&id)]).map(|_| json!({})) }
            }
            "Runtime.releaseObjectGroup" => {
                let g = p_str(p, "objectGroup").unwrap_or("").to_string();
                self.helper("releaseGroup", &[script::lit(&g)]).map(|_| json!({}))
            }
            "Runtime.addBinding" => {
                let name = match need_str(p, "name") { Ok(n) => n.to_string(), Err(e) => return Reply::Now(Err(e)) };
                if !is_identifier(&name) { return Reply::Now(Err(CdpError::invalid("Invalid binding name"))); }
                let ctx_name = p_str(p, "executionContextName").map(String::from);
                let ctx_id = p.get("executionContextId").and_then(J::as_i64);
                if let Some(id) = ctx_id { if !self.contexts.iter().any(|c| c.id == id) { return Reply::Now(Err(CdpError::server("Cannot find execution context with given executionContextId"))); } }
                self.bindings.retain(|b| b.name != name);
                self.bindings.push(Binding { name: name.clone(), ctx_name, ctx_id });
                self.helper("bind", &[script::lit(&name)]).map(|_| json!({}))
            }
            "Runtime.removeBinding" => {
                let name = p_str(p, "name").unwrap_or("").to_string();
                self.bindings.retain(|b| b.name != name);
                self.helper("unbind", &[script::lit(&name)]).map(|_| json!({}))
            }
            _ if matches!(method, "Runtime.compileScript" | "Runtime.runScript" | "Runtime.queryObjects" | "Runtime.getHeapUsage"
                | "Runtime.globalLexicalScopeNames" | "Runtime.setAsyncCallStackDepth" | "Runtime.getIsolateId" | "Runtime.terminateExecution") =>
                Err(CdpError::unsupported(method)),
            _ => Err(CdpError::not_found(method)),
        };
        Reply::Now(r)
    }

    fn resolve_ctx(&self, p: &J, keys: &[&str]) -> Result<i64, CdpError> {
        for k in keys {
            if let Some(v) = p.get(*k) {
                if let Some(id) = v.as_i64() {
                    return if self.contexts.iter().any(|c| c.id == id) { Ok(id) } else { Err(CdpError::server("Cannot find context with specified id")) };
                }
                if let Some(u) = v.as_str() {
                    return self.contexts.iter().find(|c| c.unique == u).map(|c| c.id).ok_or_else(|| CdpError::server("Cannot find context with specified id"));
                }
            }
        }
        Ok(self.main_ctx())
    }

    fn check_object(&self, id: &str) -> Result<(), CdpError> {
        match id.rsplit_once('.') {
            Some((t, _)) if t == self.token && !t.is_empty() => Ok(()),
            Some(_) => Err(CdpError::server("Could not find object with given id")),
            None => Err(CdpError::invalid("Invalid remote object id")),
        }
    }

    fn opts(&self, p: &J) -> Result<J, CdpError> {
        let mut by_value = p_bool(p, "returnByValue");
        if let Some(s) = p.get("serializationOptions").and_then(|o| o.get("serialization")).and_then(J::as_str) {
            match s { "json" => by_value = true, "idOnly" => {}, other => return Err(CdpError::unsupported(format!("{other} serialization"))) }
        }
        Ok(json!({"byValue": by_value, "await": p_bool(p, "awaitPromise"), "group": p_str(p, "objectGroup")}))
    }

    fn evaluate(&mut self, sid: &str, p: &J) -> Reply {
        let prep = (|| {
            let expr = need_str(p, "expression")?.to_string();
            self.resolve_ctx(p, &["contextId", "uniqueContextId"])?;
            let opts = self.opts(p)?;
            Ok::<_, CdpError>(format!("{}.ev({},{})", script::prelude(), script::lit(&expr), script::json_arg(&opts)))
        })();
        match prep {
            Ok(src) => self.run_eval(sid, p, &src),
            Err(e) => Reply::Now(Err(e)),
        }
    }

    fn call_function_on(&mut self, sid: &str, p: &J) -> Reply {
        let prep = (|| {
            let src = need_str(p, "functionDeclaration")?.to_string();
            let this = p_str(p, "objectId").map(String::from);
            match &this {
                Some(id) => self.check_object(id)?,
                None => {
                    if p.get("executionContextId").is_none() && p.get("uniqueContextId").is_none() {
                        return Err(CdpError::server("Either ObjectId or executionContextId or uniqueContextId must be specified"));
                    }
                    self.resolve_ctx(p, &["executionContextId", "uniqueContextId"])?;
                }
            }
            let args = p.get("arguments").cloned().unwrap_or(json!([]));
            if !args.is_array() { return Err(CdpError::invalid("Invalid parameters: arguments: array expected")); }
            for a in args.as_array().into_iter().flatten() {
                if let Some(id) = a.get("objectId").and_then(J::as_str) { self.check_object(id)?; }
            }
            let opts = self.opts(p)?;
            let this_js = this.as_deref().map(script::lit).unwrap_or_else(|| "null".into());
            Ok(format!("{}.call({},{},{},{})", script::prelude(), script::lit(&src), this_js, script::json_arg(&args), script::json_arg(&opts)))
        })();
        match prep {
            Ok(src) => self.run_eval(sid, p, &src),
            Err(e) => Reply::Now(Err(e)),
        }
    }

    fn run_eval(&mut self, sid: &str, _p: &J, src: &str) -> Reply {
        let j = match self.eval_json(src) { Ok(j) => j, Err(e) => return Reply::Now(Err(e)) };
        if let Some(e) = j.get("perr").and_then(J::as_str) { return Reply::Now(Err(CdpError::server(e.to_string()))); }
        if let Some(e) = j.get("internal").and_then(J::as_str) { return Reply::Now(Err(CdpError::server(format!("Anvil helper failed: {e}")))); }
        if let Some(pid) = j.get("pending").and_then(J::as_u64) {
            let id = self.cur_id.clone();
            self.pending.insert(pid, Pending { id, session: sid.to_string() });
            // Most promises settle in a microtask or two; answer right away when they do.
            let _ = self.page.pump(0);
            self.tick();
            return Reply::Later;
        }
        Reply::Now(Ok(j))
    }
}

fn is_identifier(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(ch) if ch.is_alphabetic() || ch == '_' || ch == '$') && c.all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
}
