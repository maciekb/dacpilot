# 0001 — Frontend owns RBJ biquad PEQ curve math

**Status:** accepted

The desktop UI renders real-time 60fps SVG frequency-response curves while the user drags parametric EQ handles, which requires synchronous in-browser biquad magnitude evaluation (`app/src/peqMath.ts`). Keeping a second RBJ biquad implementation inside `crates/dacpilot-protocol` had zero production callers and created drift risk with no benefit over testing the single TypeScript implementation against captured reference vectors in Vitest. `crates/dacpilot-protocol` remains the single source of truth for `PeqBand`, clamping bounds, and AutoEQ/JSON import-export, while `app/src/peqMath.ts` is the sole owner of RBJ biquad curve evaluation.
