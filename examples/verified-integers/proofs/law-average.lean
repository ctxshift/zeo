by
  let u32 := IntType.u 32
  let midpoint (left right : Word u32) : Int := (toInt left + toInt right) / 2
  let average := ZeoGenerated.fn_616c676f726974686d732e7a656f_61766572616765_
  let orderedAverage := ZeoGenerated.fn_616c676f726974686d732e7a656f_617665726167655f6f726465726564_
  have lowerBound (value : Word u32) : 0 ≤ toInt value := (Word.toInt_fits value).1
  have upperBound (value : Word u32) : toInt value ≤ 4294967295 := (Word.toInt_fits value).2
  have between (lower upper : Word u32) (ordered : toInt lower ≤ toInt upper) :
      toInt lower ≤ midpoint lower upper ∧ midpoint lower upper ≤ toInt upper := by
    dsimp [midpoint]
    omega
  have midpointFits (left right : Word u32) : u32.Fits (midpoint left right) := by
    change 0 ≤ (toInt left + toInt right) / 2 ∧ (toInt left + toInt right) / 2 ≤ 4294967295
    have := lowerBound left
    have := lowerBound right
    have := upperBound left
    have := upperBound right
    omega
  have swapped (left right : Word u32) : midpoint right left = midpoint left right := by
    simp only [midpoint, Int.add_comm (toInt right) (toInt left)]

  -- Prove that every intermediate fits the same u32 type as the inputs.
  have orderedSuccess (lower upper : Word u32) (ordered : toInt lower ≤ toInt upper) :
      orderedAverage lower upper = .ok (Word.ofInt u32 (midpoint lower upper)) := by
    let difference := toInt upper - toInt lower
    have diffFits : u32.Fits difference := by
      change 0 ≤ toInt upper - toInt lower ∧ toInt upper - toInt lower ≤ 4294967295
      have := lowerBound lower
      have := upperBound upper
      omega
    have halfFits : u32.Fits (difference / 2) := by
      change 0 ≤ toInt upper - toInt lower ∧ toInt upper - toInt lower ≤ 4294967295 at diffFits
      change 0 ≤ (toInt upper - toInt lower) / 2 ∧ (toInt upper - toInt lower) / 2 ≤ 4294967295
      omega
    have total : toInt lower + difference / 2 = midpoint lower upper := by
      dsimp [difference, midpoint]
      omega
    have two : toInt (Word.ofInt u32 2) = 2 := by decide
    have nonnegative : 0 ≤ difference := diffFits.1
    have sub : Word.binary .trap .sub upper lower = .ok (Word.ofInt u32 difference) :=
      Word.finish_of_fits .trap diffFits
    have div : Word.binary .trap .div (Word.ofInt u32 difference) (Word.ofInt u32 2) =
        .ok (Word.ofInt u32 (difference / 2)) := by
      simp [Word.binary, Word.toInt_ofInt diffFits, two, Int.tdiv_eq_ediv_of_nonneg nonnegative,
        Word.finish_of_fits .trap halfFits]
    have add : Word.binary .trap .add lower (Word.ofInt u32 (difference / 2)) =
        .ok (Word.ofInt u32 (midpoint lower upper)) := by
      simp [Word.binary, Word.toInt_ofInt halfFits, total,
        Word.finish_of_fits .trap (midpointFits lower upper)]
    change (Word.binary .trap .sub upper lower).bind (fun delta =>
      (Word.binary .trap .div delta (Word.ofInt u32 2)).bind (fun half =>
        (Word.binary .trap .add lower half).bind Outcome.ok)) = _
    simp only [sub, div, add, Outcome.bind_ok]

  have branch (left right : Word u32) : average left right =
      (if Word.le left right then
        Outcome.bind (orderedAverage left right) Outcome.ok
      else Outcome.bind (orderedAverage right left) Outcome.ok) := rfl
  have success (left right : Word u32) :
      average left right = .ok (Word.ofInt u32 (midpoint left right)) := by
    rw [branch]
    by_cases order : toInt left ≤ toInt right
    · simp [Word.le, order, orderedSuccess left right order]
    · have reverse : toInt right ≤ toInt left := by omega
      simp [Word.le, order, orderedSuccess right left reverse, swapped left right]

  intro ⟨left, right⟩ _
  let result := Word.ofInt u32 (midpoint left right)
  have decoded : toInt result = midpoint left right := Word.toInt_ofInt (midpointFits left right)
  refine ⟨result, success left right, ?_⟩
  change toInt result = midpoint left right ∧
    min (toInt left) (toInt right) ≤ toInt result ∧
    toInt result ≤ max (toInt left) (toInt right) ∧ average right left = .ok result
  have bounds : min (toInt left) (toInt right) ≤ toInt result ∧
      toInt result ≤ max (toInt left) (toInt right) := by
    rw [decoded]
    by_cases order : toInt left ≤ toInt right
    · simpa [Int.min_eq_left order, Int.max_eq_right order] using between left right order
    · have reverse : toInt right ≤ toInt left := by omega
      simpa [Int.min_eq_right reverse, Int.max_eq_left reverse, swapped left right] using
        between right left reverse
  exact ⟨decoded, bounds.1, bounds.2, by rw [success right left, swapped left right]⟩
