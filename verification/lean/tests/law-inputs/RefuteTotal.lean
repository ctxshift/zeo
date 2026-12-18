import Obligations

open Zeo

example : ¬ ZeoLaws.law_fails.property :=
  Law.failure_refutes_total (args := Word.ofInt (IntType.i 8) 0) rfl rfl
