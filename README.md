# Quorum Browser

**“Success” is a bold claim. Check it.**

[Try the web demo](https://quorumproof.com/browser/#demo) · [Get the desktop preview](https://github.com/Quorum-Proof/quorum-browser/releases/tag/v0.2.0) · [Run a workflow](engine/README.md)

Quorum Browser is a free, open source desktop browser from QuorumProof. Open two pages, choose **Split**, then **Compare**. It matches amounts, dates and document numbers row by row and shows the ones that do not agree. To follow a single page, select **Check page changes**, record a reference, change or reload the page and check it again.

![Quorum Browser new tab page with Proof and the browser tools](docs/browser.png)

## Choose what to try

| Experience | What runs | Suggested first test |
| --- | --- | --- |
| Web demo | A sample form in your current browser | Reserve eight kits and check why the page shows 15 left. No installation or account needed. |
| Desktop browser | Chromium in Electron, with separate web and toolbar processes | Browse two pages side by side, inspect a certificate, save a workspace and export a PDF. |
| [Anvil workflow engine](engine/README.md) | A separate Rust and V8 command line program for Linux | Repeat the reservation with the same steps on two fixtures. Inspect which expectation failed. |
| [QuorumProof Runtime pilot](https://quorumproof.com/browser/#pilot) | A managed workspace with signed rules and a separately provisioned connector | Approve a sample quantity and review the result of an offline stock check. |
| [Managed policy](docs/MANAGED-POLICY.md) | Your own signing key, a policy folder for the whole computer and a copy of the activity record in your log system | Sign a policy, then try to put an older one back. |

The browser and automation engine are licensed under [Apache 2.0](LICENSE). You can run or modify them without an account. QuorumProof separately offers paid deployment, policy management and verification inside its Runtime. This repository includes the managed client. The private service, operator credentials, signing keys and customer configurations are separate.

## Developer preview 0.2.0

Use public test pages and sample data. Avoid sensitive accounts, secrets and real transactions. This preview requires **manual updates**. See the [security notes](SECURITY.md) and [release verification guide](docs/VERIFY.md).

| Platform | How to start |
| --- | --- |
| macOS on Apple silicon | Extract the ZIP and open Quorum Browser.app if macOS permits. The local project signature has no Apple Developer ID or notarization. |
| Windows x64 | Extract the complete ZIP. Inside the folder, open Quorum Browser.exe if permitted. The signing certificate is issued by the project. This preview uses temporary cookies and site storage on Windows. |
| Linux x64 | Extract the tar.gz, enter the extracted folder and run `./quorum-browser` in a desktop session with Chromium dependencies and sandbox support. Use a folder with no space anywhere in its path. Chromium's sandbox helper cannot start the browser from one. |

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
- Shift D pairs two loaded tabs of the same privacy type. Click a pane to move navigation controls to it. Compare reads both pages on this computer, up to 150,000 characters each.
- The page check keeps an in-memory SHA-256 fingerprint of what it read for that tab and address. A matching fingerprint cannot confirm a backend update or a visual change.
- The shield shows connection details. **Site controls** sets HTTPS, request methods, domain allow and block lists, tracker filtering, file downloads, exports, search provider and history. Ctrl or Command P saves a PDF. Shift S with the same modifier saves the visible portion as a PNG.
- **Workspaces** groups regular tabs. Saving strips queries and fragments. This can change how a saved page reopens. Private tabs share a temporary session until the last one closes.

The release has no background profile import, automatic update service, password manager or extension store. It does not take over as the default browser.

## Compare an old system with a new one

Compare reads visible text, field values, frames from the same site and open web components. It writes one table row per line and matches rows by document number, account or item.

- **Same value, different format is not a difference.** `$1,234.50` equals `1234.50`, `05/06/2027` equals `2027-05-06` and `INV10422` equals `INV-10422`. Amounts are compared exactly, never as floating point numbers.
- **A real difference is named.** You see the document, the column, both values and how far apart they are. Missing rows, repeated rows, reversed signs, changed currencies and changed units each have their own message.
- **What could not be read is said.** A frame from another site, a closed component, a grid that shows only some of its rows or a page over the limit gives the answer *Not fully checked*. It never gives *Values match*.

Password, card and one-time code fields are never read. Text inside images and drawings is not read. Two pages that agree can still both be wrong, so check the books as well.

### Run the 12-fault check

```sh
npm run erp
```

This opens two made-up systems on your computer. The old one uses frames, forms and nested tables. The new one uses web components and asks for its data in one POST. Three clean runs have to raise no alarm. Then twelve faults are planted, one at a time and all together, and each has to be caught. A test page also tries 16 ways to send a write, from an image address to a background worker, and none may reach the server. Other checks take a protection away and confirm that the fault then gets through. The faults are listed in [tests/erp/data/faults.json](tests/erp/data/faults.json). To look at the pages yourself, run `node tests/erp/server.cjs`.

### Then check the books

Two screens can agree and still be wrong. On a managed computer, a [named check](docs/NAMED-CHECKS.md) asks what the books hold for every value on both pages and writes one receipt that anyone can verify offline. Run `npm run demo` to try it on made-up books. Both screens agree on 110 values, and the new books are 47 cents short.

### Read-only work on a system that posts to read

Many business systems send reads as POST, and some change data on a GET. A signed policy can name both. See [read-only rules](docs/READ-ONLY-RULES.md).

## Development

The toolbar is local HTML in `app/ui`. Main-process decisions, site permissions and web views live in `app/main.cjs`. The page reader is `app/lib/extract.cjs` and the comparison is `app/lib/compare.cjs`. `npm run sbom` writes a parts list for the browser and the engine. `scripts/admin.cjs` signs policies and checks receipts and logs. Reviewed IPC methods are in `app/preload.cjs`. The automation engine has its own build and tests in `engine/`. Use synthetic fixtures for contributions. Please include a regression test for a changed behavior. See [NOTICE](NOTICE) for attribution and branding.
