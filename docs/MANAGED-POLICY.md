# Managed policy

For the person who sets up Quorum Browser on company computers. This is a developer preview. Try it on a test computer with sample data first.

A managed computer has a policy folder that only an administrator can change. When that folder exists, the browser is managed. No command line switch is needed, and a person cannot turn it off. If the policy is missing, damaged, expired or signed by someone else, the browser does not open. It never falls back to a personal browser.

| System | Policy folder |
| --- | --- |
| macOS | `/Library/Application Support/QuorumProof/Browser` |
| Windows | `C:\ProgramData\QuorumProof\Browser` |
| Linux | `/etc/quorumproof/browser` |

On macOS and Linux the folder, the folder above it and the files in it have to belong to root, and no other user may write to them. The browser checks this. **On Windows, set the permissions in your installer.** `C:\ProgramData` lets ordinary users create folders, and the browser does not read Windows permissions.

## Use your own key

Your key replaces ours on your computers. Nobody else can sign a policy for them, QuorumProof included.

```sh
openssl genpkey -algorithm ed25519 -out policy-key.pem
openssl pkey -in policy-key.pem -pubout -out management.pub
```

Keep `policy-key.pem` offline. Put `management.pub` in the policy folder. While you replace a key, the file can hold the old and the new one.

Without `management.pub`, the browser accepts policies signed by QuorumProof. A key in a person's own folder is ignored.

## Write and sign a policy

```json
{
  "policyVersion": 12,
  "requires": ["policy-version", "method-rules", "activity-export"],
  "workspace": "erp-rehearsal",
  "expires": 1799000000000,
  "allow": ["erp-old.example.com", "erp-new.example.com"],
  "block": [],
  "httpsOnly": true,
  "readOnly": true,
  "shields": true,
  "downloads": false,
  "exportFiles": true,
  "methodRules": [{"method": "GET", "path": "/ap/post-invoice*", "effect": "block"}],
  "activityExport": {"endpoint": "https://logs.example.com/quorum", "required": true},
  "checks": {}
}
```

```sh
node scripts/admin.cjs sign policy.json policy-key.pem > grant.json
node scripts/admin.cjs policy grant.json management.pub
```

Put `grant.json` in the policy folder. A policy that would not load is never signed.

- **`policyVersion` only goes up.** Each computer remembers the highest version it accepted, in a file and in its activity log. An older policy is refused even when its signature and dates are good. Two different policies cannot share a number.
- **A higher version takes effect by itself.** The browser closes its tabs and starts again under it. Any other change to the file stops the browser.
- **`requires` names the controls the policy depends on.** A browser that lacks one refuses the policy instead of running without it. Version 0.2.0 does not know this field, so update the browser first.
- **To stop at once,** put an empty file named `STOP` in the policy folder.

`methodRules` are explained in [read-only rules](READ-ONLY-RULES.md) and `checks` in [named checks](NAMED-CHECKS.md).

## Send a copy of the activity record to your log system

A person with full control of a computer can rewrite the log on it. They cannot rewrite a copy that already left.

```json
"activityExport": {"endpoint": "https://logs.example.com/quorum", "outbox": false, "required": true, "maxBacklog": 1000, "maxDelaySeconds": 60}
```

Each record is one line of JSON.

```json
{"v":1,"stream":"0b2f...","seq":41,"ts":"2027-01-09T15:04:05.120Z","action":"navigation","origin_sha256":"9f86...","head":"60303..."}
```

| Field | Meaning |
| --- | --- |
| `stream` | A random name for this log. It changes when a log starts over, which is worth an alert. A log that only lost its last records does not start over: the browser stops. |
| `seq`, `ts`, `action` | The number, time and kind of the record. |
| `origin_sha256` | The hash of the site. Well-known sites can be guessed from it. |
| `head` | The hash of the whole log up to this record. |

No page text, title, address, reason, file name or password is ever part of a line.

- **`endpoint`** receives lines by HTTPS POST. Its certificate has to be trusted by the computer. A redirect does not count as delivered. The address cannot hold a password or token.
- **`outbox`** writes the same lines to `activity-outbox.ndjson` in the browser's data folder. Use it with the forwarder you already run when your log system needs a sign-in.
- **`required`** makes it strict. The browser does not open until the log system has the records so far. It stops when more than `maxBacklog` records are waiting or the oldest has waited longer than `maxDelaySeconds`. Without it, the person sees a warning and can go on.

To compare the copy with a log taken from a computer, run `node scripts/admin.cjs log company-log.ndjson activity.jsonl`.

## Limits

This policy applies inside this browser. It does not restrict another program, a modified build or a person with administrator rights. The version record lives in the person's own profile. Someone who deletes both that record and the activity log starts from zero, which your log system sees as a new stream.
