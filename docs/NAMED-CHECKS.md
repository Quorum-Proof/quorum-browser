# Named checks

A comparison shows whether two screens agree. A named check asks whether the books agree with them.

The browser takes the numbers it read from two open pages (documents, accounts, customers, vendors, items, amounts, quantities and dates) and gives them to a check program on the same computer. The program answers with what each set of books holds and signs the answer. The browser then compares screen and books itself and writes one receipt. Anyone with the public key can check that receipt later, offline.

```sh
npm run managed
```

This runs a made-up example. Both screens agree on 110 values. The books behind the new system are 47 cents short and name a customer that does not exist, and the check finds both. To try it by hand, run `npm run demo`, choose **Compare**, then open **Managed** and choose **Old and new books**.

## In the policy

```json
"checks": {
  "erp-cutover": {
    "title": "Old and new books",
    "connector": "<sha256 of the check program>",
    "manifest": "<sha256 of the definition of the check>",
    "resultKey": "<Ed25519 public key, one line of base64>"
  }
}
```

The program is a file named `check-erp-cutover` in the policy folder (`check-erp-cutover.exe` on Windows). If its hash does not match the policy, it does not run. QuorumProof Runtime supplies the program and the key as part of a paid engagement. You can also write your own.

## What the program receives

One line of JSON on standard input.

```json
{"version":2,"check":"erp-cutover","manifest":"...","request":"5f0c...","asked":"2027-01-09T15:04:05.120Z",
 "context":{"workspace":"erp-rehearsal","policy":12,"policy_sha256":"...","browser":"0.2.0","screens":{"left":"...","right":"..."},"unread":{"left":0,"right":0}},
 "claims":[{"key":"INV|10422","field":"amount","left":"1234.5 USD","right":"1234.5"}]}
```

- `key` is the document or account, with its letters and digits apart and leading zeros removed. A document with several lines has `line`. A document listed twice has `copy`.
- `field` is one of a fixed list: amount, qty, price, debit, credit, date, due, customer, vendor, account, item and a few page totals. A page cannot add a word of its own. Values that do not fit are left out and counted.
- `left` and `right` are the two screens. `null` means the value is not there.

A person sees how many values will be handed over and approves each run. No page text, address, title or file name is included.

## What it answers

One JSON object on standard output, `{"body": "...", "signature": "..."}`. `body` is a JSON text and `signature` is its Ed25519 signature in base64.

```json
{"product":"QuorumProof Runtime","version":2,"check":"erp-cutover","manifest":"...","request_sha256":"...","job":"j-...","issued":"2027-01-09T15:04:09.311Z",
 "passed":false,"evidence":{"bundle_sha256":"...","chain_head_sha256":"..."},
 "rows":[{"left":"1234.5 USD","right":"1234.03 USD"}]}
```

`rows` has one entry for each claim, in the same order: the value in the left books and the value in the right books. An entry of `null` means the check does not cover that value. The receipt counts those apart, so they never look checked. `request_sha256` is the hash of the line it received. `passed` is the program's own result over all the books it checked.

The browser refuses the answer if the signature, the check, the definition, the question or the time does not fit, or if a value is missing or malformed. It never takes `passed` as proof that the values tie. If the values tie but `passed` is false, the receipt says so.

## The receipt

The receipt holds the question, the signed answer and the comparison of every value. To check one:

```sh
node scripts/admin.cjs receipt receipt.json result-key.txt
```

The receipt is rebuilt from the signed parts and has to come out identical, so a change to any byte is refused. It shows that the holder of the result key gave this answer to this question. It does not show that the books themselves are right.
