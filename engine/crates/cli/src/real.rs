//! Real crate wiring. Keep this file small so everything else stays testable with fakes.

use crate::args::{PageCmd, PageOptions, Reach};
use crate::run::{self, Deps, Extracted};
use anvil_css::{InteractionState, StyleEngine};
use anvil_extract::Options as ExtractOptions;
use anvil_net::{Client, NetConfig};
use anvil_page::{Page, PageConfig, SharedLocalStorage};
use anvil_types::{BrowserContext, BrowserCookie, ContextFactory, Error, ErrorKind, Fetcher, PageApi, PageFactory, Result, Viewport};
use std::ffi::OsString;
use std::io;
use std::sync::Arc;

pub fn run_cli<I>(args: I) -> i32
where
    I: IntoIterator<Item = OsString>,
{
    let deps = Deps {
        enter_sandbox: &anvil_sandbox::enter,
        make_page: &make_real_page,
        extract: &real_extract,
        run_lanes: &anvil_lanes::run,
        serve_cdp: &|cfg, reach| anvil_cdp::serve_contexts(cfg, context_factory(reach)),
        serve_mcp: &|| anvil_mcp::serve_stdio(page_factory()?),
    };
    // Not `.lock()`: page and server threads print too, and would wait for it as long as the server runs.
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    run::execute(args, &deps, &mut stdout, &mut stderr)
}

fn make_real_page(opts: &PageOptions, kind: PageCmd) -> Result<Box<dyn PageApi>> {
    let mut net_cfg = NetConfig {
        proxy: opts.proxy.clone(),
        allow_private: opts.allow_private,
        allow_hosts: opts.allow_hosts.clone(),
        ..NetConfig::default()
    };
    if let Some(ua) = &opts.user_agent {
        net_cfg.user_agent = ua.clone();
    }
    let client = Arc::new(Client::new(net_cfg)?);
    let page = Page::for_navigation(PageConfig {
        view: opts.viewport,
        fetcher: client,
        scripts: opts.scripts,
        images: kind.needs_images(),
    })?;
    Ok(Box::new(page))
}

fn page_factory() -> Result<PageFactory> {
    let client: Arc<dyn Fetcher> = Arc::new(Client::new(NetConfig::default())?);
    Ok(Arc::new(move || {
        let mut page = Page::new(PageConfig {
            view: Viewport::default(),
            fetcher: Arc::clone(&client),
            scripts: true,
            images: true,
        })?;
        page.set_eval_timeout(3000);
        Ok(Box::new(page))
    }))
}

/// One browser context: its own network client (cookie jar and cache) and its own localStorage.
struct RealContext { client: Arc<Client>, local: SharedLocalStorage }
impl BrowserContext for RealContext {
    fn new_page(&self) -> Result<Box<dyn PageApi>> {
        let mut page = Page::new(PageConfig {
            view: Viewport::default(),
            fetcher: self.client.clone(),
            scripts: true,
            images: true,
        })?;
        page.set_shared_local_storage(self.local.clone());
        Ok(Box::new(page))
    }
    fn cookies(&self) -> Result<Vec<BrowserCookie>> { Fetcher::cookies(&*self.client) }
    fn set_cookies(&self, all: Vec<BrowserCookie>) -> Result<()> { Fetcher::set_cookies(&*self.client, all) }
}

fn context_factory(reach: Reach) -> ContextFactory {
    Arc::new(move || {
        let client = Arc::new(Client::new(NetConfig { allow_private: reach.private, allow_hosts: reach.hosts.clone(), ..NetConfig::default() })?);
        Ok(Arc::new(RealContext { client, local: SharedLocalStorage::default() }) as Arc<dyn BrowserContext>)
    })
}

fn real_extract(
    kind: PageCmd,
    html: &str,
    base_url: &str,
    viewport: Viewport,
    main_only: bool,
) -> Result<Extracted> {
    let doc = anvil_html::parse_document(html);
    let styles = StyleEngine::new().compute(&doc, viewport, &InteractionState::default());
    let opts = ExtractOptions {
        main_only,
        base_url: base_url.to_string(),
        visible_only: true,
    };
    match kind {
        PageCmd::Text => Ok(Extracted::Text(anvil_extract::text(&doc, &styles, &opts))),
        PageCmd::Markdown => Ok(Extracted::Text(anvil_extract::markdown(&doc, &styles, &opts))),
        PageCmd::Snapshot => Ok(Extracted::Text(anvil_extract::snapshot(&doc, &styles))),
        PageCmd::Links => Ok(Extracted::Json(anvil_extract::links(&doc, base_url))),
        PageCmd::Tables => Ok(Extracted::Json(anvil_extract::tables(&doc))),
        other => Err(Error::new(
            ErrorKind::Unsupported,
            format!("extract is not used for `{}`", other.as_str()),
        )),
    }
}
