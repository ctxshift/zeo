import Lean
import Zeo.Eval
import Zeo.Integer
import Zeo.Law
import Zeo.Loop
import Zeo.Memory
import Zeo.Recursion
import Zeo.Sequence

initialize zeoModelSimp : Lean.Meta.SimpExtension ←
  Lean.Meta.registerSimpAttr `zeo_model "generated Zeo definitions"

-- Record names without generating equation theorems for large definitions.
initialize Lean.registerBuiltinAttribute {
  name := `zeo_model_unfold
  descr := "allow candidate tactics to unfold a generated Zeo definition"
  add := fun name _ kind => zeoModelSimp.add (.toUnfold name) kind
}
