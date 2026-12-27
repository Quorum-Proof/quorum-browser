# Anvil workflow engine

Anvil is the automation component of Quorum Browser. This separate Rust executable has its own DOM, style, layout, rendering and input code and uses V8 to execute JavaScript. Its results can differ from Chromium. Use Linux x86-64 with a current Rust toolchain, Cargo, a C/C++ build environment, Python 3 and support for Linux sandboxing. The first build needs access to dependency registries and the V8 build artifact.

## Reproduce a missing kit

From this directory run

```sh
cargo build --locked --release -p anvil-cli
bin=target/release/anvil
"$bin" demo 8
"$bin" prove 8 --frames > paired.json
```

Eight reservations should leave 16 of the original 24 kits. One version of the sample page displays 15. The comparison succeeds when the clean reference passes and the deliberately changed page fails the expected stock check. A workflow receipt describes observed behavior on a page. Verify external state separately.

## Try other workflows

```sh
python3 tools/flows/examples.py examples
"$bin" run --frames examples/keyboard.json > keyboard.json
"$bin" run examples/table.json > table.json
python3 tools/flows/matrix.py examples/orders.json examples/orders.csv results --binary "$bin"
```

Choose fresh output names. The examples include forms, keyboard controls, tables, tabs, viewport changes and a deliberate error. The matrix runner substitutes CSV values and reports each result. The browser checks these fixtures offline. Use only authorized test pages and sample data.

## Open a staging system

A workflow is offline unless you add `--web`, which opens public HTTPS addresses. Private addresses stay closed. To test a staging system inside your own network, name it.

```sh
"$bin" run --web --allow-host erp-staging.example.com:8443 flow.json > result.json
```

- **One exact host.** Give a name or an address, with a port when you want only that port. Repeat the option for more hosts, up to 16. Wildcards, ranges and full URLs are refused.
- **Nothing beside it.** Other private hosts stay closed, also when a page or a redirect on the named host points to them. A name that starts resolving to this computer is refused.
- **Never cloud metadata.** 169.254.169.254, its IPv6 and container forms, and link-local addresses cannot be opened by any option.
- **This computer needs a port.** Use `127.0.0.1:8443` for a local test server.
- **The receipt says so.** `allowed_hosts` lists every private host that was opened.

The page commands and `serve` take the same option. The certificate has to be trusted by this computer, so install your company authority in the system store first. Use an account with a read-only role.

## Check this build

```sh
python3 tools/flows/verify.py "$bin"
python3 tools/flows/regression.py "$bin"
python3 tools/flows/test_matrix.py
python3 tools/smoke/driver.py "$bin"
python3 tools/smoke/mcp.py "$bin"
```

For a tool interface, use `"$bin" mcp` with a local MCP client over standard input and output. The command line and MCP process are separate from personal desktop tabs. Keep browser control endpoints private.

## Write a test

Save the following as `tiny.json`. Run `"$bin" run --frames tiny.json > tiny-result.json`. Use a single hyphen in place of the input file to read standard input.

```json
{
  "name": "Dispatch state",
  "pages": {
    "/": "<button id='go' onclick='document.querySelector(\u0022p\u0022).textContent=\u0022Packed\u0022'>Pack</button><p>Ready</p>"
  },
  "steps": [
    {"op": "open", "url": "/"},
    {"op": "expect", "target": "p", "text": "Ready"},
    {"op": "click", "target": "#go"},
    {"op": "wait", "target": "p", "text": "Packed", "stable_ms": 120},
    {"op": "expect", "target": "p", "text": "Packed"}
  ]
}
```

Every step has an `op` and may have a short `label`. Start with `open`. Offline URLs are paths beginning with a slash. Include the matching HTML in `pages`. Local fixture addresses resolve under `https://demo.anvil.test`. Offline runs have no network access. Unknown operations, unknown step fields and ambiguous assertions are rejected. A targeted action requires exactly one CSS match. Use an explicit `expect` to check the outcome of an action.

| Action | Fields and behavior |
| --- | --- |
| open | `url` and optional `tab`. A new tab name creates a page. Reusing a name navigates it |
| switch, close | `switch` requires `tab`. Closing the current tab restores the most recently used one |
| back, forward, reload | Navigate the current tab |
| click, hover, focus | `target` selects an enabled, visible control. A covered center fails |
| fill, type, clear | `target` plus `value` for fill or type. Fill replaces text. Type uses the caret. Clear takes no value |
| check, uncheck, select | `target` for a native checkbox, radio or select. Select requires the option `value` |
| press | `key`, such as Tab, Shift+Tab, Control+a, Enter or Space |
| scroll, scroll_into_view | Integer `x` and `y` for scroll, or a `target` for scroll_into_view |
| resize | `width` and `height` from 160 to 2400 CSS pixels |
| wait, settle | Wait for a selector or condition. Settle asks the browser to process pending work |
| expect | Check one condition after a bounded settle. The first mismatch stops the run |
| extract | Collect matching text or a named `attribute` from up to 500 matches. Raw extraction can include hidden nodes |
| read | `format` is text, markdown, html, snapshot, links or tables |
| screenshot | Record a viewport PNG. `--frames` captures every step and reuses identical images |

Element conditions include `text`, `contains`, `value`, `count`, `visible`, `checked`, `disabled`, `focused`, or `attribute` with `equals`. Use `null` for an absent attribute. Page conditions are `title` or `url` without a target. Text checks use rendered text with whitespace collapsed. Use `count` for zero or multiple matches. Visibility checks require a rendered box and visible style. Use screenshots for clipping and visual appearance.

`wait` accepts `timeout_ms` from 1 to 15000, default 2000. `stable_ms` must be shorter than that timeout. It requires repeated matching observations over the chosen period. The page can still change later. A run has up to 128 steps, six open tabs and a 2 MiB input limit. A 60-second budget is checked between steps. Individual actions and final settlement can extend the elapsed time. Receipts have a 24 MiB capture and result budget. Screenshots, raw extracts and page messages may contain sensitive content. Keep them local.

For batches, write `{{column}}` in a step's `value`, `text`, `contains`, `equals` or `label` string. Use those exact column names in the CSV. A cell supplies literal text. Selectors and operations stay fixed. Use one to four workers and at most 64 rows, or 12 when capturing all frames. Include at least one expectation per plan.
