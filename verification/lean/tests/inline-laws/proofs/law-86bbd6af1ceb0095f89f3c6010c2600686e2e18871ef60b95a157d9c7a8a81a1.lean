by
  let u32 := IntType.u 32
  let average := ZeoGenerated.fn_696e7075742e7a656f_61766572616765_
  let ordered := ZeoGenerated.fn_696e7075742e7a656f_6f7264657265645f61766572616765_
  intro left right
  change (match Outcome.ok (Word.eq left right) with
    | .ok false => True
    | .ok true => (average left right).bind (fun value => .ok (Word.eq value left)) = .ok true
    | .failed _ => False)
  by_cases same : left = right
  · subst right
    have orderedId : ordered left left = .ok left := by
      let zero := Word.ofInt u32 0
      have zeroFits : u32.Fits 0 := by decide
      have sub : Word.binary .trap .sub left left = .ok zero := by
        simpa only [Word.binary, Int.sub_self] using Word.finish_of_fits .trap zeroFits
      have div : Word.binary .trap .div zero (Word.ofInt u32 2) = .ok zero := by decide
      have exactWord : Word.ofInt u32 (toInt left) = left := by
        cases left with
        | mk bits => simp [Word.ofInt, toInt, u32, IntType.u]
      have add : Word.binary .trap .add left zero = .ok left := by
        change Word.finish u32 .trap (toInt left + toInt zero) = .ok left
        rw [Word.toInt_ofInt zeroFits, Int.add_zero, Word.finish_of_fits .trap (Word.toInt_fits left), exactWord]
      change (Word.binary .trap .sub left left).bind (fun delta =>
        (Word.binary .trap .div delta (Word.ofInt u32 2)).bind (fun half =>
          (Word.binary .trap .add left half).bind Outcome.ok)) = _
      simp [sub, div, add]
    have averageId : average left left = .ok left := by
      change (if Word.le left left then (ordered left left).bind Outcome.ok
        else (ordered left left).bind Outcome.ok) = _
      simp [orderedId]
    simp [averageId, Word.eq]
  · simp [Word.eq, same]
