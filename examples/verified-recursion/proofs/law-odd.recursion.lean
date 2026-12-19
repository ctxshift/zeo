by
  intro n _
  let zero := Word.ofInt (IntType.u 8) 0
  let one := Word.ofInt (IntType.u 8) 1
  change Recursion.Decreases _ _ _ n
    (if Word.le n zero then .ok false else
      Recursion.Step.fromOutcome (Word.binary .trap .sub n one)
        (fun next => .call _ next fun value => .ok (!value)))
  have hzero : toInt zero = 0 := by decide
  have hone : toInt one = 1 := by decide
  by_cases base : toInt n ≤ 0
  · simp only [Word.le, hzero, base, decide_true, if_true]
    exact .ok
  · have bounds := Word.toInt_fits n
    change 0 ≤ toInt n ∧ toInt n ≤ 255 at bounds
    have fits : (IntType.u 8).Fits (toInt n - 1) := by
      change 0 ≤ toInt n - 1 ∧ toInt n - 1 ≤ 255
      omega
    let previous := Word.ofInt (IntType.u 8) (toInt n - 1)
    have sub : Word.binary .trap .sub n one = .ok previous := by
      unfold Word.binary
      rw [hone]
      exact Word.finish_of_fits .trap fits
    simp only [Word.le, hzero, base, decide_false, sub, Recursion.Step.fromOutcome]
    refine .call trivial ?_ (fun _ _ => .ok)
    change (toInt previous).toNat < (toInt n).toNat
    rw [Word.toInt_ofInt fits]
    omega
