private def printWitness (name : String) (outcome : Zeo.Outcome (Zeo.Word (Zeo.IntType.i 128))) : IO Unit :=
  match outcome with
  | .ok value => IO.println (name ++ "\t" ++ toString (Zeo.toInt value))
  | .failed reason =>
    let message := match reason with
    | .integerOverflow => "integer overflow"
    | .divisionByZero => "division by zero"
    | .invalidShiftCount => "invalid shift count"
    | .numericConversionFailed => "numeric conversion failed"
    | .arrayIndexOutOfBounds => "array index out of bounds"
    | .sliceIndexOutOfBounds => "slice index out of bounds"
    | .subsliceOutOfBounds => "subslice out of bounds"
    IO.println (name ++ "\t" ++ message)
