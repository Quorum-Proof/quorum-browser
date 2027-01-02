# Read-only rules

**Restrict request methods** lets GET, HEAD and OPTIONS through and stops everything else. That is not enough for many business systems. Some send reads as POST, so the screen stays empty. Some change data on a GET, so the filter lets a write through.

A signed policy can add `methodRules` to handle both.

```json
"readOnly": true,
"methodRules": [
  {"method": "GET", "path": "/ap/post-invoice*", "effect": "block", "note": "Posts an invoice"},
  {"method": "GET", "path": "/app/invoice.do", "query": {"action": "post"}, "effect": "block"},
  {"method": "POST", "path": "*/$batch", "effect": "allow", "body": "odata-batch"},
  {"method": "POST", "path": "/services/rest/query/v1/suiteql", "effect": "allow"}
]
```

| Field | What it does |
| --- | --- |
| `method` | GET, HEAD, OPTIONS, POST, PUT, PATCH, DELETE, `WS` for a live connection, or `*` for all of them. |
| `path` | The address after the host. `*` stands for any characters, slashes included. |
| `effect` | `block` or `allow`. |
| `host` | Optional. Limits the rule to one domain and its subdomains. |
| `query` | Optional. Names a query value, such as `{"action": "post"}`. `*` means any value. |
| `body` | Optional, on an allowed POST. `odata-batch` or `graphql`. The request passes only if every part of it is a read. |
| `note` | Optional. Up to 120 characters, for the person who reads the policy. |

## How a request is judged

1. The site lists come first, as before.
2. **A block rule always wins.** It applies whether or not read-only mode is on. Upper case, encoded characters, doubled slashes, a slash or dot at the end and `;` parameters do not get around it. A GET rule also stops HEAD and a live connection, and a PATCH rule stops MERGE. A method named in the address or the form, and every request inside a batch, is judged as well. A rule for `/admin/*` covers `/admin` too.
3. In read-only mode, an allow rule opens one POST path or one live connection. It matches the plain spelling only. PUT, PATCH and DELETE can never be opened.
4. A request with a method override header is stopped in read-only mode, and whenever the policy has a block rule.
5. Everything else follows the method filter. A policy without `methodRules` behaves exactly as it did before.

If a rule is malformed, the policy is refused. If a request body cannot be read, it counts as a write.

## What the body checks cover

- **`odata-batch`** opens every request inside the batch. One write, one change set or one address on another site stops the whole batch. Block rules also apply to the addresses inside.
- **`graphql`** passes queries and stops mutations, subscriptions and saved queries that arrive without their text.

## Limits

A rule sees the request, not what the server does with it. A GET that looks harmless can still change data. Use an account with a read-only role in the business system as well, and test the rules on a staging copy. A stopped request appears in the comparison panel and in the managed activity log. After 20 different ones on a page the rest are counted on one line. Private tabs are not logged.
