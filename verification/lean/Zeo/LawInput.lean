import Lean

open Lean Elab Term

/-- Parse a complete isolated input before elaborating it in the generated context. -/
elab (name := zeoLawTerm) "zeo_law_term% " label:str text:str : term <= expectedType => do
  let input := text.getString
  let fileName := label.getString
  let term ← ofExcept (Parser.runParserCategory (← getEnv) `term input fileName)
  if let some placeholder := term.find? (fun stx =>
      (stx.isAtom && (stx.getAtomVal == "sorry" || stx.getAtomVal == "admit")) ||
      (stx.isIdent && (stx.getId == `sorryAx || stx.getId == `_root_.sorryAx))) then
    throwErrorAt placeholder "{fileName}: verification terms cannot use sorry, admit or sorryAx"
  if let some escape := term.find? (fun stx =>
      stx.isOfKind `Lean.Parser.Tactic.runTac || stx.isOfKind `Lean.byElab ||
      stx.isOfKind `Lean.Parser.Term.set_option || stx.isOfKind `Lean.Parser.Tactic.set_option) then
    throwErrorAt escape "{fileName}: verification terms cannot run custom elaborators or change Lean options"
  if let some external := term.find? (fun stx =>
      stx.isOfKind `zeoLawTerm || stx.isOfKind `Lean.includeStr ||
      stx.isOfKind `Lean.Parser.Tactic.bvCheck || stx.isOfKind `Lean.Parser.Tactic.bvTrace) then
    throwErrorAt external "{fileName}: verification terms cannot access external files or invoke nested verifier elaboration"
  withTheReader Core.Context (fun ctx => { ctx with fileName, fileMap := input.toFileMap }) do
    elabTermEnsuringType term expectedType
