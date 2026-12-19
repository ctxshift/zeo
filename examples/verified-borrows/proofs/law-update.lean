by
  rintro ⟨⟨items, size⟩, index, delta, unrelated⟩ allowed
  obtain ⟨atZero, old, untouched, contents, bound⟩ := allowed
  change items = [old, untouched] at contents
  subst items
  let updated := Word.ofInt (IntType.u 8) (toInt old + toInt delta)
  have fits : (IntType.u 8).Fits (toInt old + toInt delta) := by
    have left := (Word.toInt_fits old).1
    have right := (Word.toInt_fits delta).1
    change 0 ≤ toInt old + toInt delta ∧ toInt old + toInt delta ≤ 255
    exact ⟨Int.add_nonneg left right, bound⟩
  have added : Word.binary .trap .add old delta = .ok updated :=
    Word.finish_of_fits .trap fits
  let output : FixedArray (Word (IntType.u 8)) 2 := ⟨[updated, untouched], rfl⟩
  have readOld : FixedArray.get (⟨[old, untouched], size⟩ : FixedArray _ 2) 0 = .ok old := rfl
  have setNew : FixedArray.set (⟨[old, untouched], size⟩ : FixedArray _ 2) 0 updated =
    .ok output := rfl
  refine ⟨⟨output, unrelated, updated, untouched⟩, ?_, ?_⟩
  · simp only [ZeoLaws.law_update.run, zeo_model, Memory.Allocation.contents_create,
      Memory.Allocation.contents_replace, atZero, readOld, added, setNew, Outcome.bind_ok]
    rfl
  · exact ⟨old, untouched, updated, rfl, rfl, Word.toInt_ofInt fits, rfl, rfl, rfl⟩
