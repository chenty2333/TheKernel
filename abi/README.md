# ABI models and experiments

For normal kernel work use the [product ABI guide](../docs/abi.md).
This directory also contains standalone experiments. Their inputs,
comparison rules and outputs are not interchangeable with the product
guest suite.

| Question | Entry point |
| --- | --- |
| What does the pinned Linux source check? | [x86_64 model and census](linux-x86_64/README.md) |
| How do I exercise individual conditions or pairs? | [Extended probes](extended-v2/README.md) and [running instructions](extended-v2/RUNNING.md) |
| How do I tell an unavailable prerequisite from an observed result? | [Diagnostics](diagnostic/README.md) and [prerequisites](diagnostic/prerequisites/README.md) |
| Which LTP assertions correspond to modeled checks? | [LTP analysis](ltp/README.md) and [crosswalk](ltp/crosswalk/README.md) |
| How was a candidate evaluated? | [Experiment protocol](experiment/README.md) and [independent evaluator](experiment/independent/README.md) |
| How were earlier versions selected? | [Historical cohort](history/README.md) |
| What was specific to the FreeBSD follow-up? | [Continuation protocol](freebsd-continuation/README.md) |

Some protocols require external fixtures, particular releases or local
run directories. The presence of a protocol does not mean those inputs
ship here or that a run succeeded. `make test SUITE=tools` tests the tools;
it does not reproduce the experiments.
