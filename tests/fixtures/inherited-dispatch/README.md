# Inherited-dispatch fixtures

`d10-package.json` is a current native FSL emission of the multi-source D10
case. It contains its original operand rows, declaration names, captured
use locations and source regions. No admission rows or regions are backfilled
by the IR tests.

The FSL producer is `tests/it/replay_multi_source.rs::d10_units(false)`: the
original `test:d10:u1` and `test:d10:u2` units pass through parsing, unit
admission/selection, checking and `fsl_package::emit_checked`. Their authored
text is retained in `d10-u1.native` and `d10-u2.native`; `d10-model.json` is the
exact selected model supplied to that producer. The reader test uses that exact input and independently checks its original
query family, inheritance/redefinition and population membership.

The dispatch controls retain the original Sub static context, ConfigVersion
selected family and complete candidate order. The conversion control resolves
and rewires the original operand slots, requiring the complete wire value to
remain equal and the admitted index-form graph to match node for node.
