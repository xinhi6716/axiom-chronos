# Synthetic fixture oracle

All amounts here use the **synthetic** fixture tariff, not production PRICES.
`expected.json` is hand-computed; never regenerate it using `score.py`.
All recorded paths are relative. Times below are seconds; input timestamps are ms.

## Timeline and counts

The two claimed modules are wishes (0) and panels (10), verified at 200 and 300.
The TSV ends with w1 superseded by w2, and w2/p1 verified: finished is true,
one distinct fix unit and one edge in the longest fix chain.
Heartbeats at -10 and 400 do not extend the wall: start 0, end 300, wall 300.

Four receipt intervals: w1 [20,80], p1 [60,120], w2 [150,190], p1 [230,260].
Only the first two overlap (20 s). Duration sum = 60+60+40+30 = 190;
busy union = [20,120] + [150,190] + [230,260] = 170 s.
Eligible window [0,300]: busy share 170/300; idle share 130/300;
mean concurrency 190/300.

Brief completions are 15 (wishes), 50 (panels), 145 (wishes).
Attempt readiness waits are 5, 10, 5, 180; nearest-rank p95 is 180.
One review starts at 90.

Accept intervals use the last built/verified state preceding each endpoint:
wishes [80,130] (failure), wishes [190,200] (verification), panels [260,300]
(verification). The earlier panels built at 120 is replaced by its built at 260.
There are 3 accept runs; lengths 50,10,40 have nearest-rank p95 50.

Idle [0,20], [120,150], [190,230], [260,300] totals 130:

- waiting_claude: [12,15] + [140,145] = 8;
- accept_queue: [120,130] + [190,200] + [260,300] = 60;
- other: 17+15+30 = 62;
- wish_down, hangs, builds, barriers: 0.

No consecutive-event gap exceeds 120 s. No event reclaims a module.
The journal contributes one resume and 1.5+2 = 3.5 intervention minutes.

## Token and USD arithmetic

The four Codex reports respectively cost 2.500, 2.300, 0.485, 0.280 USD,
total 5.565. Input totals 1,800,000, of which 350,000 cached and 1,450,000
uncached; output totals 180,000. `ignored.changed.json` is not a report for
scoring, but is still copied and hashed by freeze, as is `.provenance`.

Claude message-1 is duplicated across files. Field-wise maxima give
100,000 input, 200,000 cache read, 30,000 5m write, 20,000 1h write, 2,000 output:
0.300+0.060+0.1125+0.120+0.030 = 0.6225 USD.
Message-2 has no write breakdown; all 10,000 creation tokens are 5m:
0.060+0.003+0.0375+0.015 = 0.1155 USD.
Claude total 0.738; `<synthetic>` is ignored. Budget contributes 0.250 USD.
Priced total = 5.565+0.738+0.250 = **6.553 USD**; unknown_usage is empty.

## Additional matrix oracles

T3 prices three streamed versions at field-wise maxima, not the last record:
3.000+0.060+0.1125+0.120+0.045 = 3.3375 USD. The same id in another
session adds 0.0045, and a missing-breakdown message adds 0.1155: 3.4575.

T6 creates an eligible [0,2100] window, with busy [0,1800]. The only internal
event gap >120 is [1800,1980]. A long activity [0,2000], short activity
[2000,2020], accept [0,2040], build [0,2060], release at 2000 and re-claim
at 2080 deliberately overlap. Idle attribution in priority order is:
wish_down 180, hangs 20, waiting_claude 20, accept_queue 20, builds 20,
barriers 20, other 20; total 300. A new built state at 2100 gives the final
verification a zero-length accept interval, not an interval from the old build.

T7/T8 create isolated Git repositories and CLI arguments at test runtime;
no temporary or machine-local path is persisted in these fixtures.
T9 binds repository artifacts on disk; these tests never create the real manifest.
T10 checks the four Claude, five Codex and five Gemini IDs explicitly named in
the test matrix, their required rate fields, Claude cache-write fields, and Gemini
pooled zero rates. CONTEXT's PRICES block was not supplied with this request, so
the test does not invent exact production rates or additional model IDs.
# Plan B fixture extension

The original expectations are retained. New values are hand-computed: two final
verified units (w2 replaces w1; p1 has two attempts), hence first_pass_rate 0 and
one review / two verified units = 0.5. Two verified modules divide 1,800,000 Codex
input tokens into 900,000 per module and 1,450,000 uncached into 725,000. Claude
tokens are 352,000 + 41,000 = 393,000, or 196,500 per module. work_kind and
decision_pending were never recorded, so gate_only_units and idle_tokens are null.

