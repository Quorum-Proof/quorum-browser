# Compare two sample loads offline

Run from the folder containing app, scripts and tests. Requires Node.js 22.16 or newer. No npm step, Electron, network or separate key service is needed for these commands. This is a synthetic rehearsal only.

```sh
node scripts/rerun-demo.cjs example
node scripts/rerun.cjs check example/first example/result-key.txt
node scripts/rerun.cjs check example/second example/result-key.txt --prev example/first
```

The demo needs a fresh folder. The first check deliberately exits 3 for HOLD even though the replay matches. The second exits 0. Run separately in shells that stop on nonzero status. For the reduced case and a new comparison use

```sh
node scripts/rerun.cjs check example/reduced example/result-key.txt
node scripts/rerun.cjs make example/load-1.json example/load-2.json example/result-key.txt --out replay
node scripts/rerun.cjs check replay example/result-key.txt
```

All three above return 3. Exit codes for make and check are 0 for PASS, 3 for a completed HOLD, 1 for rejected input or file errors, and 2 for usage. The demo generator returns 0 when all examples were built and replayed. Use an empty new name for each output. No files are overwritten.

## Read the example

| Pair | Earlier open | Later open | What happened | Answer |
| --- | ---: | ---: | --- | --- |
| 1 and 2 | 4 of 46 | 4 of 46 | The invoice matches, the credit is new, the customer stays open and both totals change | HOLD |
| 2 and 3 | 4 of 46 | 0 of 46 | Four now match, 42 stay tied, 28 remain outside | PASS |
| 2 and reduced 3 | 4 of 46 | 0 of 45 | One field left the check, three matches unconfirmed, zero fixes credited | HOLD |

A new demo creates a fresh in-memory Ed25519 key and request identifiers. Only its public key is saved. The answers, evidence hashes, check counts and policy context are stand-ins. No Runtime pack, real policy, ERP, release or external approval is involved. Two builds of the fixture intentionally differ. Given identical source files and history, the comparison and text are byte reproducible.

## Run the desktop rehearsal

On macOS with the project dependencies installed, run this separately from the offline example. Pick a new output folder. The test uses Electron, a local example ledger and its own temporary profile.

```sh
node tests/erp/managed.cjs artifacts/paired-rehearsal --sample-rerun
```

The desktop rehearsal verifies its own results during the test. Its temporary profile and external test key are not retained as an offline verification package. To replay files with the standalone command, use the offline example above.

The normal managed fixture omits check counts. Comparing two of those receipts yields HOLD with CHECK_COUNTS_MISSING even if all values agree. The optional fixture counts one comparison per synthetic ledger ID and requires the request to cover that exact set.

The first run matches 70 of 74. Replacing the faulty sample ledger with the clean one produces 74 of 74. Reopening the original ledger returns to 70 of 74. The first comparison must clear four differences. The second must report four new ones and HOLD. The verifier replays the earlier comparison as part of that second check. The two outputs are `rerun.json` and `control-rerun.json`.

This fixture covers all 74 values. The three-load example above covers only 46 so it can demonstrate what happens when a field leaves the check. The fixture uses a local stand-in for the system of record. It does not connect to a customer system or change the installed browser.

## Comparing more than two loads

Supply every previous comparison in order with `--prev`. Each covered row and each required field remains an obligation across the supplied history. If an earlier total disappears or falls outside the check, repeating that reduced load keeps the result on HOLD. Cover the total again to resolve the missing coverage. A restored row does not earn fix credit for the interval when it was absent.

Without history the command compares only the two supplied receipts. It cannot know that a previous load existed. Recreate older sample reports and text files from the original receipts with this version before replaying them.

## Strict sample format

The output schema is `quorumproof.rerun-strict/1`. It stores both run summaries, a predecessor digest or null, `comparable`, `bar`, `counts`, `answer` and the full row union. The only answers are PASS and HOLD. This format has no dispositions, accepted counts or approval mode. Rebuild earlier reports from the original inputs in order before linking them. Reports with a different schema fail exact replay.

The supplied inputs use `quorumproof.screen-tieout/1`. Request and answer timestamps use UTC with uppercase T and Z and optional decimal fractions of a second. Request order and the inclusive answer window (60 seconds early through 900 seconds late) use all supplied digits. A timestamp with different trailing zeros can denote the same instant. The original strings are retained in the inputs.

## How coverage affects the result

* `bar.codes` lists blocking conditions. `bar.notes` reports nonblocking changes. Any later open difference or failed later Runtime result forces HOLD, even with an empty list of scope errors.
* The check follows each covered ID and each covered record type and field. For the sample, the type is the key prefix before the first vertical bar, with separate groups for bare ledger IDs and empty total keys. Line and copy numbers identify individual rows within that obligation. If a covered ID disappears or loses coverage, or a later row lacks coverage for a previously checked type and field, the result includes COVERAGE_LOST. See `coverage_lost` for IDs and `coverage_lost_fields` for type and field pairs. This includes a new invoice with an unchecked customer. An equal number of covered rows cannot offset a loss.
* `added` and `removed` in the bar list every entering and leaving ID. An added, covered invoice under an existing field rule is an addition alone. `coverage_gained` lists newly covered existing rows and covered additions under previously unchecked field rules. A due date outside both checks remains outside. The tool cannot infer a field missing from both inputs.
* Additions and wider coverage can pass if the earlier run has no open differences and all other checks pass. They are recorded as ROW_SET_CHANGED or COVERAGE_GAINED and make `comparable` false. With earlier differences, these changes block and any apparent fixes become `unconfirmed`. Any removal blocks, including a tied document that might have been paid. No reason for departure is inferred.
* Both pages must be fully read in both runs. Missing or changed check totals, a changed policy version or digest, and a changed Browser version block in either direction. Such changes preclude fix credit. A failed later Runtime result alone does not suppress like-for-like row changes. Screen digests may change with the values. Counts do not identify individual Runtime checks. Receipts do not establish the executable's identity or coverage beyond the recorded claims.

## Input and replay limits

* Both source files must be exact UTF-8 Browser screen-tieout/1 receipts. The existing tieout.cjs verifyReceipt runs for each with one result public key, supplied as the single base64 SPKI line from the policy or a public PEM. Use only made-up files. The sample workspace allowlist is cutover-rehearsal and rerun-sample. A workspace name cannot establish that data is synthetic.
* A different check, definition, workspace, reused job or request, identical run, non-increasing request time, malformed context, ambiguous copy number, changed bytes or wrong key rejects the pair with exit 1. SAME_RUN, OUT_OF_ORDER, WORKSPACE_CHANGED, CHECK_CHANGED, DEFINITION_CHANGED and INVALID_RECEIPT_OR_KEY are rejection errors. They produce no comparison. Inputs need the Browser v2 typed request, complete identifying context, and a sensible pair of check counts if present. A missing pair of counts, as in the minimal Browser stand-in, produces HOLD.
* Identity is key/line/field/copy with an empty line and copy 1 by default. Rows are sorted by ID. Repeated listings use Browser's occurrence number, not a persistent line identifier. Reordering indistinguishable copies can change their alignment. The report carries the union of all rows, the earlier and later states and all four values in left screen, right screen, left books, right books order. A null row vector means absent. Outside has no books. A blank value in a covered row is interpreted by Browser's sameValue.
* The JSON labels cleared, new, still_open and moved mean fixed, new, persistent and changed. Fixed means only that an open value now ties under comparable recorded conditions. Held and restated separate unchanged and changed tied values. A lost value stays visible as left_check, gone or dropped. A removed outside row is outside_removed. New coverage produces now_covered or found_by_wider_check. An entering row is added, new_document_open or outside. A tied value alone need not be correct.
* Each output contains from.receipt.json, to.receipt.json, rerun.json and rerun.txt. Recompute with check using the same external public key. Supply --prev DIR once per earlier directory, oldest first, on both make and check. Every link is replayed and its exact later file must be the next earlier file. Without --prev, make starts a separate history. Retain the intended starting point and key separately. No rerun signature, authorized waiver or guarantee against deleting or replacing a whole history is implied. Unsupported options are rejected.
* Each regular input file is limited to 16 MiB and the public key to 4 KiB. Browser limits a load to 5,000 claims. Keep all samples local. The decision about what to release remains with the people responsible.

## Tests

```sh
node --test tests/rerun.test.cjs
node tests/rerun-bytes.cjs
node tests/rerun-scale.cjs
```

The slower byte test flips one bit once at each byte position, then checks the untouched files again. The scale test times seven in-memory runs on 74 and 5,000 synthetic rows. No claim about other hardware or workloads follows.
