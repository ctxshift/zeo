import Lean

open Lean Elab Term

/-- Parse a complete isolated input before elaborating it in the generated context. -/
elab "zeo_law_term% " label:str text:str : term <= expectedType => do
  let input := text.getString
  let fileName := label.getString
  let term ← ofExcept (Parser.runParserCategory (← getEnv) `term input fileName)
  withTheReader Core.Context (fun ctx => { ctx with fileName, fileMap := input.toFileMap }) do
    elabTermEnsuringType term expectedType
