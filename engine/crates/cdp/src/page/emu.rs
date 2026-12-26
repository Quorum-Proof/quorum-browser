//! Emulation, Network, Log, Performance, Accessibility and the small domains. A request
//! is accepted only when it matches what Anvil already does; anything else is an error.
use super::*;

impl PageThread {
    /// Cookies of this page's browser context. `getCookies` without urls means this page's URL, as in Chrome.
    fn cookie_call(&mut self, method: &str, p: &J) -> Res {
        let ctx = self.hub.context_of(&self.id).ok_or_else(|| CdpError::server("This page has no browser context"))?;
        match method {
            "Network.getCookies" => {
                let urls: Vec<String> = match p.get("urls").and_then(J::as_array) {
                    Some(a) => a.iter().filter_map(|u| u.as_str().map(String::from)).collect(),
                    None => vec![self.url.clone()],
                };
                let v: Vec<J> = ctx.cookies()?.iter().filter(|c| urls.iter().any(|u| crate::cookies::matches_url(c, u))).map(crate::cookies::to_cdp).collect();
                Ok(json!({"cookies": v}))
            }
            "Network.getAllCookies" | "Storage.getCookies" => {
                let v: Vec<J> = ctx.cookies()?.iter().map(crate::cookies::to_cdp).collect();
                Ok(json!({"cookies": v}))
            }
            "Network.setCookies" | "Storage.setCookies" => { crate::cookies::merge(&*ctx, p.get("cookies").unwrap_or(&J::Null))?; Ok(json!({})) }
            "Network.setCookie" => { crate::cookies::merge(&*ctx, &J::Array(vec![p.clone()]))?; Ok(json!({"success": true})) }
            "Network.deleteCookies" => { crate::cookies::delete(&*ctx, p)?; Ok(json!({})) }
            _ => { ctx.set_cookies(Vec::new())?; Ok(json!({})) }
        }
    }

    pub(super) fn misc_call(&mut self, sid: &str, method: &str, p: &J) -> Res {
        match method {
            "Emulation.setDeviceMetricsOverride" => {
                if p_bool(p, "mobile") { return Err(CdpError::unsupported("mobile emulation")); }
                let w = p_f64(p, "width").unwrap_or(0.0);
                let h = p_f64(p, "height").unwrap_or(0.0);
                let s = p_f64(p, "deviceScaleFactor").filter(|s| *s > 0.0).unwrap_or(1.0);
                if !(0.0..=10_000_000.0).contains(&w) || !(0.0..=10_000_000.0).contains(&h) || s > 16.0 {
                    return Err(CdpError::invalid("Invalid parameters: width, height or deviceScaleFactor out of range"));
                }
                let v = Viewport {
                    width: if w > 0.0 { w as f32 } else { self.viewport.width },
                    height: if h > 0.0 { h as f32 } else { self.viewport.height },
                    scale: s as f32,
                };
                self.page.set_viewport(v)?;
                self.viewport = v;
                Ok(json!({}))
            }
            "Emulation.clearDeviceMetricsOverride" => {
                let v = Viewport::default();
                self.page.set_viewport(v)?;
                self.viewport = v;
                Ok(json!({}))
            }
            "Emulation.setTouchEmulationEnabled" => off(p, "enabled", "touch emulation"),
            "Emulation.setScriptExecutionDisabled" => off(p, "value", "disabling scripts on a live page"),
            "Emulation.setEmulatedMedia" => {
                let media = p_str(p, "media").unwrap_or("");
                if !matches!(media, "" | "screen") { return Err(CdpError::unsupported(format!("emulating {media} media"))); }
                for f in p.get("features").and_then(J::as_array).into_iter().flatten() {
                    let name = f["name"].as_str().unwrap_or("");
                    let value = f["value"].as_str().unwrap_or("");
                    let default = match name {
                        "prefers-color-scheme" => "light",
                        "prefers-reduced-motion" | "prefers-contrast" | "prefers-reduced-transparency" | "prefers-reduced-data" => "no-preference",
                        "forced-colors" => "none",
                        _ => "\u{0}",
                    };
                    if !value.is_empty() && value != default { return Err(CdpError::unsupported(format!("emulating {name}: {value}"))); }
                }
                Ok(json!({}))
            }
            "Emulation.setFocusEmulationEnabled" => {
                note_no_effect(method, "an Anvil page always behaves as focused");
                Ok(json!({}))
            }
            "Emulation.setCPUThrottlingRate" => if p_f64(p, "rate").unwrap_or(1.0) == 1.0 { Ok(json!({})) } else { Err(CdpError::unsupported("CPU throttling")) },
            "Emulation.setUserAgentOverride" | "Network.setUserAgentOverride" => {
                if p_str(p, "userAgent").map_or(true, |u| u.is_empty()) { Ok(json!({})) } else { Err(CdpError::unsupported("user agent overrides")) }
            }
            "Emulation.setLocaleOverride" => if p_str(p, "locale").map_or(true, str::is_empty) { Ok(json!({})) } else { Err(CdpError::unsupported("locale overrides")) },
            "Emulation.setTimezoneOverride" => if p_str(p, "timezoneId").map_or(true, str::is_empty) { Ok(json!({})) } else { Err(CdpError::unsupported("timezone overrides")) },
            "Emulation.setGeolocationOverride" | "Emulation.clearGeolocationOverride" => Err(CdpError::unsupported("geolocation")),
            "Emulation.setDefaultBackgroundColorOverride" => Err(CdpError::unsupported("background color overrides")),
            "Emulation.setEmulatedVisionDeficiency" => if p_str(p, "type") == Some("none") { Ok(json!({})) } else { Err(CdpError::unsupported("vision deficiency emulation")) },
            "Emulation.setIdleOverride" | "Emulation.clearIdleOverride" | "Emulation.setOrientationOverride" => Err(CdpError::unsupported(method)),

            "Network.enable" => { self.flag(sid, |s| s.network = true); Ok(json!({})) }
            "Network.disable" => { self.flag(sid, |s| s.network = false); Ok(json!({})) }
            "Network.setCacheDisabled" => off(p, "cacheDisabled", "disabling the HTTP cache"),
            "Network.setExtraHTTPHeaders" => {
                if p.get("headers").and_then(J::as_object).map_or(true, |h| h.is_empty()) { Ok(json!({})) } else { Err(CdpError::unsupported("extra HTTP headers")) }
            }
            "Network.emulateNetworkConditions" => {
                let plain = !p_bool(p, "offline") && p_f64(p, "latency").unwrap_or(0.0) == 0.0
                    && p_f64(p, "downloadThroughput").unwrap_or(-1.0) <= 0.0 && p_f64(p, "uploadThroughput").unwrap_or(-1.0) <= 0.0;
                if plain { Ok(json!({})) } else { Err(CdpError::unsupported("network condition emulation")) }
            }
            "Network.setBypassServiceWorker" => {
                note_no_effect(method, "Anvil runs no service workers");
                Ok(json!({}))
            }
            "Network.getResponseBody" => Err(CdpError::server("No resource with given identifier found: Anvil keeps no response bodies (PageApi reports loads, not bodies)")),
            "Network.getCookies" | "Network.getAllCookies" | "Network.setCookies" | "Network.setCookie" | "Network.deleteCookies" | "Network.clearBrowserCookies"
            | "Storage.getCookies" | "Storage.setCookies" | "Storage.clearCookies" => self.cookie_call(method, p),
            "Network.clearBrowserCache" | "Network.setBlockedURLs" | "Network.getRequestPostData" | "Network.emulateNetworkConditionsByRule" =>
                Err(CdpError::unsupported(method)),
            "Fetch.disable" => Ok(json!({})),
            "Fetch.enable" => Err(CdpError::unsupported("request interception (Fetch domain)")),

            "Log.enable" => { self.flag(sid, |s| s.log = true); Ok(json!({})) }
            "Log.disable" => { self.flag(sid, |s| s.log = false); Ok(json!({})) }
            "Log.clear" => Ok(json!({})),
            "Log.startViolationsReport" | "Log.stopViolationsReport" => Err(CdpError::unsupported(method)),
            "Console.enable" | "Console.disable" | "Console.clearMessages" => Ok(json!({})),
            "Inspector.enable" | "Inspector.disable" => Ok(json!({})),

            "Performance.enable" | "Performance.disable" => Ok(json!({})),
            "Performance.getMetrics" => Ok(json!({"metrics": [{"name": "Timestamp", "value": mono_secs()}]})),

            "Accessibility.enable" | "Accessibility.disable" => Ok(json!({})),
            "Accessibility.getFullAXTree" => {
                if p.get("frameId").and_then(J::as_str).map_or(false, |f| f != self.id) { return Err(CdpError::server("Frame with the given frameId is not found.")); }
                self.helper_json("ax", &[])
            }
            "Accessibility.getPartialAXTree" | "Accessibility.queryAXTree" | "Accessibility.getChildAXNodes" => Err(CdpError::unsupported(method)),

            "Audits.enable" => {
                note_no_effect(method, "Anvil detects no page issues, so Audits.issueAdded never fires");
                Ok(json!({}))
            }
            "Audits.disable" => Ok(json!({})),
            "Security.setIgnoreCertificateErrors" => off(p, "ignore", "ignoring certificate errors"),
            "Security.enable" | "Security.disable" => Ok(json!({})),
            _ => Err(CdpError::not_found(method)),
        }
    }

    fn flag(&mut self, sid: &str, f: impl FnOnce(&mut Sess)) { if let Some(s) = self.sessions.get_mut(sid) { f(s); } }

    pub(super) fn layout_metrics(&mut self) -> Res {
        let m = self.helper_json("metrics", &[])?;
        let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
        let (w, h, sx, sy, cw, ch) = (n("w"), n("h"), n("sx"), n("sy"), n("cw"), n("ch"));
        // LayoutViewport sizes are integers in the protocol.
        let (wi, hi) = (w.round() as i64, h.round() as i64);
        let layout = json!({"pageX": sx.round() as i64, "pageY": sy.round() as i64, "clientWidth": wi, "clientHeight": hi});
        let visual = json!({"offsetX": 0, "offsetY": 0, "pageX": sx, "pageY": sy, "clientWidth": w, "clientHeight": h, "scale": 1, "zoom": 1});
        let content = json!({"x": 0, "y": 0, "width": cw, "height": ch});
        Ok(json!({"layoutViewport": layout, "visualViewport": visual, "contentSize": content,
            "cssLayoutViewport": layout, "cssVisualViewport": visual, "cssContentSize": content}))
    }
}

/// Accepts the "off" value of a switch Anvil has no "on" for.
fn off(p: &J, key: &str, what: &str) -> Res {
    if p_bool(p, key) { Err(CdpError::unsupported(what)) } else { Ok(json!({})) }
}
