import Lean

open Lean Elab Term

/-- Parse a complete isolated input before elaborating it in the generated context. -/
elab (name := zeoLawTerm) "zeo_law_term% " label:str text:str : term <= expectedType => withRef label do
  let input := text.getString
  let fileName := label.getString
  let term ← ofExcept (Parser.runParserCategory (← getEnv) `term input fileName)
  -- The parsed syntax has proof-local offsets. Rejections here use the label in
  -- the generated module. Only elaboration runs with the proof's own file map.
  if (term.find? fun stx =>
      (stx.isAtom && (stx.getAtomVal == "sorry" || stx.getAtomVal == "admit")) ||
      (stx.isIdent && (stx.getId == `sorryAx || stx.getId == `_root_.sorryAx))).isSome then
    throwError "{fileName}: verification terms cannot use sorry, admit or sorryAx"
  if (term.find? fun stx =>
      stx.isOfKind `Lean.Parser.Tactic.runTac || stx.isOfKind `Lean.byElab ||
      stx.isOfKind `Lean.Parser.Term.set_option || stx.isOfKind `Lean.Parser.Tactic.set_option).isSome then
    throwError "{fileName}: verification terms cannot run custom elaborators or change Lean options"
  if (term.find? fun stx =>
      stx.isOfKind `zeoLawTerm || stx.isOfKind `Lean.includeStr ||
      stx.isOfKind `Lean.Parser.Tactic.bvCheck || stx.isOfKind `Lean.Parser.Tactic.bvTrace).isSome then
    throwError "{fileName}: verification terms cannot access external files or invoke nested verifier elaboration"
  try
    withoutErrToSorry <|
      withTheReader Core.Context (fun ctx => { ctx with fileName, fileMap := input.toFileMap }) do
        withRef term <| elabTermAndSynthesize term expectedType
  catch error =>
    throwError "{fileName}: {error.toMessageData}"
