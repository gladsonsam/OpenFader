# FX functional catalogue provenance

`factory.json` contains 70 generic FX records (`presettype=9`, `presetera=2`)
from the user-authorized Master Fader computer inspection. Only names,
algorithm IDs and the 515 values matching the active `core::fx::dl32s::Field`
schemas are retained. The 87 inactive source fields, unknown reverb word1,
presentation identifiers, UUIDs, UI assets and implementation code are excluded.
Legacy percentage-domain FX records are excluded. Names are trimmed for display.
This is a factory library, not a source of reset or unobserved mixer defaults.

Source executable: 78779904 bytes, SHA256
`af30706cfd0bc65e5c33f425c5a7a5436301feae27e250ba2472fc6db21e0f58`.
The inspected functional region starts at executable offset 6553600, length
393216, SHA256
`45bdd6790da220714288a4b5611821b5f849f68d4a2f3c3b20452082991aa8d0`.
Qt binary JSON blocks were independently decoded with validation. Source records
124–193 supply IDs; parameter `fxgeneric_N` maps only to named active Field.word N.
Native app version metadata was unavailable; physical transaction evidence used
DL32S firmware `0106000100000002`.

Native factory recall omits some explicit source values and can leave independent
mixer readback different from its UI. OpenFader instead writes every known active
field in one guarded sparse type5 frame. Same-algorithm selector-last and
cross-algorithm selector-first shapes were independently read back on hardware;
selector-last across algorithms was rejected because the old domain clamped decay.
Every recall still requires complete current bank/revision witnesses and fresh
independent readback of requested values and all untouched state. Catalogue data
alone does not certify each preset or algorithm on hardware.

The nine source Boolean values on the named Sweep enable field are canonicalized
to numeric native enum0/1 before typed f32 catalogue deserialization. No other
Boolean or unknown field receives this conversion. Invalid embedded catalogue
data fails closed to an empty list rather than panicking the control session.
