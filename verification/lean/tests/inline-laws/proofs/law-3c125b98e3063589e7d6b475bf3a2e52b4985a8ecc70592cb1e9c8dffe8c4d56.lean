by
  let u32 := IntType.u 32
  let average := ZeoGenerated.fn_696e7075742e7a656f_61766572616765_
  let ordered := ZeoGenerated.fn_696e7075742e7a656f_6f7264657265645f61766572616765_
  let midpoint (lower upper : Word u32) : Int := (toInt lower + toInt upper) / 2
  have bounds (value : Word u32) : 0 ≤ toInt value ∧ toInt value ≤ 4294967295 :=
    Word.toInt_fits value
  have orderedSuccess (lower upper : Word u32) (order : toInt lower ≤ toInt upper) :
      ordered lower upper = .ok (Word.ofInt u32 (midpoint lower upper)) := by
    let difference := toInt upper - toInt lower
    have lowerBounds := bounds lower
    have upperBounds := bounds upper
    have diffFits : u32.Fits difference := by
      change 0 ≤ toInt upper - toInt lower ∧ toInt upper - toInt lower ≤ 4294967295
      omega
    have halfFits : u32.Fits (difference / 2) := by
      change 0 ≤ (toInt upper - toInt lower) / 2 ∧ (toInt upper - toInt lower) / 2 ≤ 4294967295
      omega
    have total : toInt lower + difference / 2 = midpoint lower upper := by
      dsimp [difference, midpoint]
      omega
    have resultFits : u32.Fits (midpoint lower upper) := by
      change 0 ≤ (toInt lower + toInt upper) / 2 ∧ (toInt lower + toInt upper) / 2 ≤ 4294967295
      omega
    have sub : Word.binary .trap .sub upper lower = .ok (Word.ofInt u32 difference) :=
      Word.finish_of_fits .trap diffFits
    have two : toInt (Word.ofInt u32 2) = 2 := by decide
    have nonnegative : 0 ≤ difference := diffFits.1
    have div : Word.binary .trap .div (Word.ofInt u32 difference) (Word.ofInt u32 2) =
        .ok (Word.ofInt u32 (difference / 2)) := by
      simp [Word.binary, Word.toInt_ofInt diffFits, two, Int.tdiv_eq_ediv_of_nonneg nonnegative,
        Word.finish_of_fits .trap halfFits]
    have add : Word.binary .trap .add lower (Word.ofInt u32 (difference / 2)) =
        .ok (Word.ofInt u32 (midpoint lower upper)) := by
      simp [Word.binary, Word.toInt_ofInt halfFits, total, Word.finish_of_fits .trap resultFits]
    change (Word.binary .trap .sub upper lower).bind (fun delta =>
      (Word.binary .trap .div delta (Word.ofInt u32 2)).bind (fun half =>
        (Word.binary .trap .add lower half).bind Outcome.ok)) = _
    simp only [sub, div, add, Outcome.bind_ok]
  have success (left right : Word u32) :
      average left right = .ok (Word.ofInt u32 (midpoint left right)) := by
    change (if Word.le left right then (ordered left right).bind Outcome.ok
      else (ordered right left).bind Outcome.ok) = _
    by_cases order : toInt left ≤ toInt right
    · simp [Word.le, order, orderedSuccess left right order]
    · have reverse : toInt right ≤ toInt left := by omega
      simp [Word.le, order, orderedSuccess right left reverse, midpoint,
        Int.add_comm (toInt right) (toInt left)]
  intro left right
  change (average left right).bind (fun l => (average right left).bind
    (fun r => .ok (Word.eq l r))) = .ok true
  simp [success, midpoint, Int.add_comm (toInt right) (toInt left), Word.eq]
