by
  intro n allowed
  let body := ZeoLaws.law_odd.body
  let measure := ZeoLaws.law_odd.measure
  change ∃ result, Recursion.Evaluates body (body n) (.ok result) ∧
    result = decide (toInt n % 2 = 1)
  induction n using WellFounded.induction (InvImage.wf measure Nat.lt_wfRel.wf) with
  | h n ih =>
    let zero := Word.ofInt (IntType.u 8) 0
    let one := Word.ofInt (IntType.u 8) 1
    have hzero : toInt zero = 0 := by decide
    have hone : toInt one = 1 := by decide
    have bounds := Word.toInt_fits n
    change 0 ≤ toInt n ∧ toInt n ≤ 255 at bounds
    let staged (offset : Nat) : Recursion.Step (Word (IntType.u 8)) Bool Bool :=
      if Word.le n zero then .ok false else
        Recursion.Step.fromOutcome (Word.binary .trap .sub n one)
          (fun next => .call offset next fun value => .ok (!value))
    by_cases base : toInt n ≤ 0
    · have nzero : toInt n = 0 := by omega
      refine ⟨false, ?_, by simp [nzero]⟩
      change Recursion.Evaluates body (staged _) (.ok false)
      simp only [staged, Word.le, hzero, base, decide_true, if_true]
      exact .ok
    · have fits : (IntType.u 8).Fits (toInt n - 1) := by
        change 0 ≤ toInt n - 1 ∧ toInt n - 1 ≤ 255
        omega
      let previous := Word.ofInt (IntType.u 8) (toInt n - 1)
      have sub : Word.binary .trap .sub n one = .ok previous := by
        unfold Word.binary
        rw [hone]
        exact Word.finish_of_fits .trap fits
      have prevInt : toInt previous = toInt n - 1 := Word.toInt_ofInt fits
      have smaller : measure previous < measure n := by
        change (toInt previous).toNat < (toInt n).toNat
        omega
      obtain ⟨value, evaluated, odd⟩ := ih previous smaller trivial
      refine ⟨!value, ?_, ?_⟩
      · change Recursion.Evaluates body (staged _) (.ok (!value))
        simp only [staged, Word.le, hzero, base, decide_false, sub, Recursion.Step.fromOutcome]
        exact .callOk evaluated .ok
      · rw [odd, prevInt]
        by_cases parity : toInt n % 2 = 1
        · have prevEven : (toInt n - 1) % 2 ≠ 1 := by omega
          simp [parity, prevEven]
        · have prevOdd : (toInt n - 1) % 2 = 1 := by omega
          simp [parity, prevOdd]
