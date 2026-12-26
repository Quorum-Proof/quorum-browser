# Quorum Browser

**“Success” is a bold claim. Check it.**

[Try the web demo](https://quorumproof.com/browser/#demo) · [Get the desktop preview](https://github.com/Quorum-Proof/quorum-browser/releases/tag/v0.2.0) · [Run a workflow](engine/README.md)

Quorum Browser is a free, open source desktop browser from QuorumProof. Open two pages, choose **Split**, then **Compare** to see which lines of text appear on just one side. To follow a single page, select **Check page changes**, record a reference, change or reload the page and check it again.

![Quorum Browser new tab page with Proof and the browser tools](docs/browser.png)

## Choose what to try

| Experience | What runs | Suggested first test |
| --- | --- | --- |
| Web demo | A sample form in your current browser | Reserve eight kits and check why the page shows 15 left. No installation or account needed. |
| Desktop browser | Chromium in Electron, with separate web and toolbar processes | Browse two pages side by side, inspect a certificate, save a workspace and export a PDF. |
| [Anvil workflow engine](engine/README.md) | A separate Rust and V8 command line program for Linux | Repeat the reservation with the same steps on two fixtures. Inspect which expectation failed. |
| [QuorumProof Runtime pilot](https://quorumproof.com/browser/#pilot) | A managed workspace with signed rules and a separately provisioned connector | Approve a sample quantity and review the result of an offline stock check. |

The browser and automation engine are licensed under [Apache 2.0](LICENSE). You can run or modify them without an account. QuorumProof separately offers paid deployment, policy management and verification inside its Runtime. This repository includes the managed client. The private service, operator credentials, signing keys and customer configurations are separate.

## Developer preview 0.2.0

Use public test pages and sample data. Avoid sensitive accounts, secrets and real transactions. This preview requires **manual updates**. See the [security notes](SECURITY.md) and [release verification guide](docs/VERIFY.md).

| Platform | How to start |
| --- | --- |
| macOS on Apple silicon | Extract the ZIP and open Quorum Browser.app if macOS permits. The local project signature has no Apple Developer ID or notarization. |
| Windows x64 | Extract the complete ZIP. Inside the folder, open Quorum Browser.exe if permitted. The signing certificate is issued by the project. This preview uses temporary cookies and site storage on Windows. |
| Linux x64 | Extract the tar.gz, enter the extracted folder and run `./quorum-browser` in a desktop session with Chromium dependencies and sandbox support. |

If your operating system blocks the preview, keep its protections enabled. Use the web demo or review and build the source. Do not install our release certificate as a trusted root.

## Run from source

Use Node.js 24 and npm from the repository root. The first installation needs the Electron runtime.

```sh
npm ci
npm test
npm start
```

`npm run smoke` runs a temporary profile against local fixtures. For a Linux virtual display use `QB_VIRTUAL_DISPLAY=1 xvfb-run -a npm run smoke`. Add `-- --qb-test-public-site` to include the public product page and its certificate. The smoke test never submits a Runtime job.

`npm run package` creates a build in an empty output directory under `artifacts/`. For a specific platform, pass a target, architecture and fresh output directory, for example `npm run package -- linux x64 artifacts/linux-01`. These are local builds. Release signing happens separately.

## Controls

- Use Command on Mac or Control on Windows and Linux. L selects the address bar, T opens a tab, W closes it, Shift T reopens a recently closed page, F searches and D saves a bookmark.
- Shift D pairs two loaded tabs of the same privacy type. Click a pane to move navigation controls to it. Compare reads visible body text locally. It samples up to 150,000 characters on each side and shows up to 30 unmatched lines per side.
- The page check keeps an in-memory SHA-256 fingerprint of the text sample for that tab and address. A matching fingerprint cannot confirm a backend update, an input value or a visual change.
- The shield shows connection details. **Site controls** sets HTTPS, request methods, domain allow and block lists, tracker filtering, file downloads, exports, search provider and history. Ctrl or Command P saves a PDF. Shift S with the same modifier saves the visible portion as a PNG.
- **Workspaces** groups regular tabs. Saving strips queries and fragments. This can change how a saved page reopens. Private tabs share a temporary session until the last one closes.

The release has no background profile import, automatic update service, password manager or extension store. It does not take over as the default browser.

## Development

The toolbar is local HTML in `app/ui`. Main-process decisions, site permissions and web views live in `app/main.cjs`. Reviewed IPC methods are in `app/preload.cjs`. The automation engine has its own build and tests in `engine/`. Use synthetic fixtures for contributions. Please include a regression test for a changed behavior. See [NOTICE](NOTICE) for attribution and branding.
