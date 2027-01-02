# Security and privacy in the developer preview

Use this release for evaluation with sample data. Report security concerns privately to engineering@quorumproof.com with the OS, release number and expected behavior. Leave credentials, personal information, browsing data and private pages out of reports and public issues.

## Scope

- Web pages use Chromium sandboxing and context isolation without a toolbar preload or direct Node.js access. Site trust follows Chromium certificate decisions. Device and notification permissions are denied. File URLs, custom schemes, HTTP authentication challenges and client certificate selection are unavailable.
- Domain rules apply to covered web requests and navigations. The optional method filter permits GET, HEAD and OPTIONS and blocks WebSockets. GET requests can change server state, so a signed policy can also block named paths and open named POST reads. A path rule cannot know what a server does with a request. Give the account a read-only role in the business system too. This is not a network firewall. Other paths including WebRTC may fall outside request filters. The small tracker list is a partial filter.
- Compare and the page check read visible text, field values, same-site frames and open web components inside an isolated world. They skip password, card and one-time code fields. The reading stays in memory on this computer. Frames from another site, closed components and drawings cannot be read, and the result says so.
- Browsing history and saved workspaces can contain private paths and titles. They use a local profile file. Do not assume profile encryption. On Windows this preview keeps web storage and cookies in memory and the profile file on disk. Private tabs share temporary storage, and searches and network requests still reach their destinations. Closing a tab does not erase records kept by websites or networks.
- Review downloads before opening them. The browser never opens a completed download for you. Operating system download origin labels have not been verified on all platforms. Compare checksums and follow local device policy.
- The browser has no automatic update mechanism. Follow releases and update manually. Neither this preview nor its workflow results carry a third-party security certification. The separate workflow engine is experimental. Keep test runs isolated and use only authorized synthetic fixtures.

## Managed pilot

An operator can provision a signed grant for a specific workspace, allowed domains, expiration and pinned programs. In a policy folder that only an administrator can change, the grant applies to the whole computer and a company's own Ed25519 key replaces ours. A missing, damaged, expired, older or stopped grant closes managed browsing. A newer one restarts it. See [managed policy](docs/MANAGED-POLICY.md). The client restricts managed private tabs and can disable exports and downloads. Managed activity stores timestamps, decisions and hashes of site origins. Common origins may be identifiable from hashes. The linked local log can detect inconsistent entries, but cannot guarantee completeness against a local administrator. A policy can send the hash of each record to the company's own log system as it happens, so a log that is rewritten later no longer matches. The operator must retain and archive the file before its 32 MiB limit. A damaged or full log stops the session.

The managed check passes one integer from 1 to 23 to the pinned connector after confirmation. The connector runs the sample stock exercise and verifies the Runtime result. The desktop client validates the returned fields and displays the job ID and hash. The example does not send open page contents to the worker or verify a production database.

A named check gives a pinned program the typed values from two open pages, after a person approves it: document, account, customer, vendor and item numbers, amounts, quantities and dates. Page text, titles, addresses and file names are not included. The browser verifies the signed answer and compares screen and books itself. See [named checks](docs/NAMED-CHECKS.md).

This policy applies inside the managed browser. It does not restrict another application, a modified build or a local administrator.
