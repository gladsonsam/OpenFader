# Native FX Reset provenance

These source-domain recipes are separate from the simulation and factory preset
catalogues. The development coordinator observed Master Fader's native Reset on a physical DL32S
with firmware `0106000100000002` on 2026-12-03. Independent complete type5 reads
captured the result, and both slots were independently restored afterward.

Observed combinations:

- FX1, Plate (algorithm 2): selector became integer 0 (None). Relative bank
  words 2–13 became f32 `[0, 2, 5, 20000, 20000, 0, 0, 0, 0.5, 20000, 1, 20]`.
  Relative word 1 stayed 0; every other bank, common and source member stayed
  unchanged.
- FX2, Tape Echo (algorithm 12): selector became integer 0. Relative word 1
  became integer 1, words 2 and 3 f32 250, word 4 f32 20 and word 5 f32 20000. The first
  observation left word 3 ambiguous because it already held f32 250. In a second
  independent physical probe, the development coordinator changed dormant relative word 3
  (PID 3663) to f32 333 while the return remained muted, then invoked native
  Reset. Fresh full readback showed word 3 restored to f32 250 alongside the
  other reset words. The recipe includes this dormant word explicitly; it is
  not inferred from the active control schema. Every other member stayed unchanged.

Local evidence, retained outside the repository:

| Capture | SHA256 |
| --- | --- |
| `/tmp/openfader-dl32s-pre-output-shelf-20261203/observed.json` | `7c87d0f4002d8aa64fa4c159bef5280c25f5c72a8c430fa1dc122d0543b84cae` |
| `/tmp/openfader-native-plate-reset-words.json` | `a17112a94a9b50e7d697784ea11fbcad9f494522c439072e649eea6f5f22fbf9` |
| `/tmp/openfader-native-tape-reset-words.json` | `35911534c746e8bc1f0101760d6682d48694e643b8a0674ad0467d6406d8bb02` |
| `/tmp/openfader-native-tape-reset-dormant-probe.json` | `35911534c746e8bc1f0101760d6682d48694e643b8a0674ad0467d6406d8bb02` |

The baseline uses `[type, address, raw, ...]` tuples; reset captures contain full
type5 address-to-word maps. `reset.rs` encodes only the observed source-algorithm
words. The four provider-owned explicit bank mappings allow the same bounded
recipes in all four slots. Physical Reset evidence covers only FX1/Plate and
FX2/Tape Echo; the other slot/algorithm combinations have no physical Reset
verification. No other source algorithm is admitted, including None.

OpenFader's sparse write places source-domain words first and selector None last.
It reuses the guarded FX transaction: current session and writer authority,
serialized output lane, complete native bank/common/source raw and revision
witness, dispatch-time recheck, and independent fresh readback after ACK. Every
untouched member must retain its value and revision; written members must match
the exact raw word and expected revision increment. Failure after dispatch is
reported as uncertain; no optimistic values or automatic rollback are used.

This code-only change has not been built, run against hardware, or visually
verified. Native app observations do not establish verification of OpenFader's
new Reset transaction or completion of integration matrix cells.
