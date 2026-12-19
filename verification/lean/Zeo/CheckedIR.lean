import Lean

/-! Independent operational semantics for the bounded scalar checked IR.
    This module uses no Zeo exporter definitions, including its word and outcome operations. -/
namespace ZeoCheckedIR

structure Width where
  bits : Nat
  signed : Bool

def Width.modulus (w : Width) : Int := 2 ^ w.bits

def Width.decode (w : Width) (bits : Nat) : Int :=
  let n : Int := bits
  if w.signed && n ≥ w.modulus / 2 then n - w.modulus else n

inductive Value where
  | unit
  | boolean (value : Bool)
  | integer (value : Int)
  deriving DecidableEq

inductive Failure where
  | overflow | zeroDivisor | shiftCount
  deriving DecidableEq

inductive Result where
  | value (value : Value)
  | failed (reason : Failure)
  | unexpectedFailure
  | invalid
  deriving DecidableEq

inductive Unary where
  | not | neg | complement

inductive Binary where
  | and | or | eq | ne | lt | le | gt | ge
  | add | sub | mul | div | rem | shl | shr | bitAnd | bitOr | bitXor

/-- A single tree grammar retains expression and statement order. A return
    leaves all enclosing scopes, whereas a block's tail is an ordinary value. -/
inductive Code where
  | literal (value : Value)
  | read (binding : Nat)
  | declare (binding : Nat)
  | store (binding : Nat) (rhs : Code)
  | update (binding : Nat) (op : Binary) (width : Option Width) (rhs : Code)
  | unary (op : Unary) (width : Option Width) (arg : Code)
  | binary (op : Binary) (width : Option Width) (lhs rhs : Code)
  | branch (cond yes no : Code)
  | choose (subject : Code) (arms : List (Option Int × Code × Code))
  | block (stmts : List Code) (tail : Code)
  | discard (expr : Code)
  | ret (expr : Code)
  | call (callee : Nat) (args : List Code)

structure Function where
  params : List Nat
  body : Code

abbrev Program := List (Nat × Function)

private inductive Exit where
  | returned (value : Value)
  | failed (reason : Failure)
  | invalid

private abbrev Store := List (Nat × Option Value)
private abbrev Eval := StateT Store (Except Exit)

private def stop (reason : Exit) : Eval α := fun _ => .error reason

private def write (binding : Nat) (value : Option Value) : Eval Unit :=
  modify fun state => (binding, value) :: state.filter (·.1 != binding)

private def read (binding : Nat) : Eval Value := do
  match (← get).lookup binding with
  | some (some value) => pure value
  | _ => stop .invalid

private def boolean : Value → Eval Bool
  | .boolean value => pure value
  | _ => stop .invalid

private def integer : Value → Eval Int
  | .integer value => pure value
  | _ => stop .invalid

private def checked (w : Width) (value : Int) : Eval Value :=
  let low := if w.signed then -(w.modulus / 2) else 0
  if low ≤ value ∧ value < low + w.modulus then pure (.integer value)
  else stop (.failed .overflow)

private def unary (op : Unary) (width : Option Width) (arg : Value) : Eval Value := do
  match op, width with
  | .not, none => return .boolean (!(← boolean arg))
  | .neg, some w => checked w (-(← integer arg))
  | .complement, some w =>
    let value ← integer arg
    return .integer (if w.signed then -value - 1 else w.modulus - 1 - value)
  | _, _ => stop .invalid

private def numeric (op : Binary) (w : Width) (a b : Int) : Eval Value :=
  let x := (a % w.modulus).toNat
  let y := (b % w.modulus).toNat
  match op with
  | .add => checked w (a + b)
  | .sub => checked w (a - b)
  | .mul => checked w (a * b)
  | .div => if b = 0 then stop (.failed .zeroDivisor) else checked w (a.tdiv b)
  | .rem => if b = 0 then stop (.failed .zeroDivisor) else pure (.integer (a.tmod b))
  | .shl | .shr =>
    if b < 0 ∨ w.bits ≤ b then stop (.failed .shiftCount)
    else match op with
      | .shl => checked w (a.shiftLeft b.toNat)
      | _ => pure (.integer (a.shiftRight b.toNat))
  | .lt => pure (.boolean (a < b))
  | .le => pure (.boolean (a ≤ b))
  | .gt => pure (.boolean (a > b))
  | .ge => pure (.boolean (a ≥ b))
  | .bitAnd => pure (.integer (w.decode (x &&& y)))
  | .bitOr => pure (.integer (w.decode (x ||| y)))
  | .bitXor => pure (.integer (w.decode (x ^^^ y)))
  | _ => stop .invalid

private def binary (op : Binary) (width : Option Width) (a b : Value) : Eval Value := do
  match op, width with
  | .eq, _ => return .boolean (a = b)
  | .ne, _ => return .boolean (a ≠ b)
  | _, some w => numeric op w (← integer a) (← integer b)
  | _, none => stop .invalid

private def callFrame (body : Eval Value) (params : List Nat) (args : List Value) : Eval Value :=
  if params.length != args.length then stop .invalid
  else
    match body.run (params.zip (args.map some)) with
    | .ok (value, _) | .error (.returned value) => pure value
    | .error reason => stop reason

mutual
  private def eval (program : Program) : Nat → Code → Eval Value
    | 0, _ => stop .invalid
    | fuel + 1, code => do
      match code with
      | .literal value => pure value
      | .read binding => read binding
      | .declare binding =>
        write binding none
        return .unit
      | .store binding rhs =>
        write binding (some (← eval program fuel rhs))
        return .unit
      | .update binding op width rhs =>
        let rhs ← eval program fuel rhs
        let old ← read binding
        write binding (some (← binary op width old rhs))
        return .unit
      | .unary op w arg => unary op w (← eval program fuel arg)
      | .binary .and _ lhs rhs =>
        if ← boolean (← eval program fuel lhs) then eval program fuel rhs else pure (.boolean false)
      | .binary .or _ lhs rhs =>
        if ← boolean (← eval program fuel lhs) then pure (.boolean true) else eval program fuel rhs
      | .binary op w lhs rhs =>
        let left ← eval program fuel lhs
        binary op w left (← eval program fuel rhs)
      | .branch cond yes no =>
        if ← boolean (← eval program fuel cond) then eval program fuel yes else eval program fuel no
      | .choose subject arms =>
        let subject ← eval program fuel subject
        evalArms program fuel subject arms
      | .block stmts tail =>
        let outer ← get
        runStatements program fuel stmts
        let value ← eval program fuel tail
        modify fun state => state.filter fun (id, _) => (outer.lookup id).isSome
        pure value
      | .discard expr =>
        let _ ← eval program fuel expr
        return .unit
      | .ret expr => stop (.returned (← eval program fuel expr))
      | .call callee args =>
        let values ← evalArgs program fuel args
        let some fn := program.lookup callee | stop .invalid
        callFrame (eval program fuel fn.body) fn.params values

  private def evalArgs (program : Program) : Nat → List Code → Eval (List Value)
    | 0, _ => stop .invalid
    | _ + 1, [] => pure []
    | fuel + 1, arg :: args => do
      let head ← eval program fuel arg
      return head :: (← evalArgs program fuel args)

  private def runStatements (program : Program) : Nat → List Code → Eval Unit
    | 0, _ => stop .invalid
    | _ + 1, [] => pure ()
    | fuel + 1, stmt :: rest => do
      let _ ← eval program fuel stmt
      runStatements program fuel rest

  private def evalArms (program : Program) : Nat → Value → List (Option Int × Code × Code) → Eval Value
    | 0, _, _ | _ + 1, _, [] => stop .invalid
    | fuel + 1, subject, (pattern, guard, arm) :: rest => do
      if pattern.all (fun literal => subject = .integer literal) then
        if ← boolean (← eval program fuel guard) then return ← eval program fuel arm
      evalArms program fuel subject rest
end

def run (program : Program) (fuel callee : Nat) (args : List Value) : Result :=
  match (eval program fuel (.call callee (args.map Code.literal))).run [] with
  | .ok (value, _) => .value value
  | .error (.failed reason) => .failed reason
  | .error (.returned _) | .error .invalid => .invalid

end ZeoCheckedIR
