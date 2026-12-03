# DL32S factory processor functional data

Source: installed Master Fader public factory data region; no artwork, UI, source code or cosmetic metadata is retained. Source executable length 78779904 bytes, SHA256 `AF30706CFD0BC65E5C33F425C5A7A5436301FEAE27E250BA2472FC6DB21E0F58`; file version metadata unavailable (coordinator supplied identity). This is candidate implementation data, not hardware acceptance evidence.

Region SHA256 `45bdd6790da220714288a4b5611821b5f849f68d4a2f3c3b20452082991aa8d0`, 393216 bytes at executable offset 6553600. Validated Qt binary JSON metadata/value blocks provide exact offsets and original-byte hashes beside each retained record. Functional source JSON and retained catalogue hashes are in admission.json.

Only explicit model 0 EQ and compressor records are candidates: 20 EQ, 8 compressor. All 10 gate records lack explicit supported model identity and are excluded. Model 1 and missing-model records are excluded, regardless of era. Legacy FX, combined channels and other preset types are outside this catalogue. No absent model is defaulted.

The provider maps engineering-unit source fields to its own canonical/native aliases. Modern EQ middle bands use the established Bell=2 type. All four Q values remain source values without conversion. Coordinator native Brass - Mid Scoop recall reports source q2=1.0 matching native float 1.0 at PID 682; seven changed words also match source HPF frequency, band gains and frequencies. This is representative mapping evidence, not whole-catalogue hardware completion. HPF enable is deliberately omitted under the existing processor preset contract, as are all other bypass/enables. Coordinator native Brass - Mid Scoop recall left HPF enable PID 651 at 0 despite source hpfEnable=true, corroborating the existing settings-only recall scope for this representative record. HPF slope is unsupported by the current provider and is not synthesized.

At runtime every candidate must match its full source key schema, explicit model 0 and supported version (2 when present); the provider registry validates every mapped field, native table encoding/limits and available capabilities, and only hardware-established EQ types 2/3/4 are admitted. No clamping occurs. Any incomplete or out-of-range candidate is omitted. Only input-family ch is advertised; returns never inherit input data.

Full-catalogue recall parity and physical firmware coverage remain pending coordinator verification. No build, test, device or hardware work was performed by this implementation worker under the code-first instruction.
