import Zeo

open Zeo

private abbrev i8 := IntType.i 8

private def bump (x : Word i8) : Outcome (Word i8) :=
  Word.binary .trap .add x (Word.ofInt i8 1)

private def safe (x : Word i8) : Prop := toInt x < 127

private def increments (x result : Word i8) : Prop :=
  toInt result = toInt x + 1

example : Law.HasInput safe :=
  ⟨Word.ofInt i8 0, by unfold safe; decide⟩

example : Law.Satisfies .total bump safe increments := by
  intro x allowed
  have one : toInt (Word.ofInt i8 1) = 1 := by decide
  have fits : i8.Fits (toInt x + 1) := by
    change -128 ≤ toInt x + 1 ∧ toInt x + 1 ≤ 127
    have lower : -128 ≤ toInt x := (Word.toInt_fits x).1
    have upper : toInt x < 127 := allowed
    omega
  exact ⟨Word.ofInt i8 (toInt x + 1),
    by simp [bump, Word.binary, one, Word.finish_of_fits .trap fits],
    Word.toInt_ofInt fits⟩

private def fails (_ : Unit) : Outcome Unit := .failed .divisionByZero

example : Law.Satisfies .conditional fails (fun _ => True) (fun _ _ => False) := by
  intro args result _ success
  contradiction

example : ¬Law.Satisfies .total fails (fun _ => True) (fun _ _ => True) :=
  Law.failure_refutes_total (args := ()) True.intro rfl

example : ¬Law.HasInput (fun _ : Unit => False) := by
  simp
