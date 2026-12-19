import Std.Tactic.BVDecide

set_option autoImplicit false

namespace Zeo.X64

abbrev Word := BitVec 32
abbrev Byte := BitVec 8

inductive Expr where
  | argument
  | literal (value : Word)
  | andImm (left : Expr) (right : Word)
  | orImm (left : Expr) (right : Word)
  | xorImm (left : Expr) (right : Word)

def eval (argument : Word) : Expr → Word
  | .argument => argument
  | .literal value => value
  | .andImm left right => eval argument left &&& right
  | .orImm left right => eval argument left ||| right
  | .xorImm left right => eval argument left ^^^ right

private def word (a b c d : Byte) : Word :=
  d ++ c ++ b ++ a

private theorem word_extract (value : Word) :
    word (value.extractLsb' 0 8) (value.extractLsb' 8 8)
      (value.extractLsb' 16 8) (value.extractLsb' 24 8) = value := by
  unfold word
  bv_decide

-- Entry at byte zero. The remaining list is the bytes at the current RIP.
-- ECX is read-only. EAX is the low 32 bits of the accumulator. RET ends
-- the observation only when it is the last byte of the artifact.
def execute (ecx : Word) : List Byte → Word → Option Word
  | [0xc3], eax => some eax
  | 0x89 :: 0xc8 :: rest, _ => execute ecx rest ecx
  | 0xb8 :: a :: b :: c :: d :: rest, _ => execute ecx rest (word a b c d)
  | 0x25 :: a :: b :: c :: d :: rest, eax => execute ecx rest (eax &&& word a b c d)
  | 0x0d :: a :: b :: c :: d :: rest, eax => execute ecx rest (eax ||| word a b c d)
  | 0x35 :: a :: b :: c :: d :: rest, eax => execute ecx rest (eax ^^^ word a b c d)
  | _, _ => none

private def immediate (opcode : Byte) (value : Word) (rest : List Byte) : List Byte :=
  opcode :: value.extractLsb' 0 8 :: value.extractLsb' 8 8 ::
    value.extractLsb' 16 8 :: value.extractLsb' 24 8 :: rest

private def lower : Expr → List Byte → List Byte
  | .argument, rest => 0x89 :: 0xc8 :: rest
  | .literal value, rest => immediate 0xb8 value rest
  | .andImm left right, rest => lower left (immediate 0x25 right rest)
  | .orImm left right, rest => lower left (immediate 0x0d right rest)
  | .xorImm left right, rest => lower left (immediate 0x35 right rest)

def compile (body : Expr) : List Byte :=
  lower body [0xc3]

private theorem execute_lower (body : Expr) (ecx eax : Word) (rest : List Byte) :
    execute ecx (lower body rest) eax = execute ecx rest (eval ecx body) := by
  induction body generalizing rest with
  | argument => rfl
  | literal value => simp [lower, immediate, execute, word_extract, eval]
  | andImm left right ih => rw [lower, ih]; simp [immediate, execute, word_extract, eval]
  | orImm left right ih => rw [lower, ih]; simp [immediate, execute, word_extract, eval]
  | xorImm left right ih => rw [lower, ih]; simp [immediate, execute, word_extract, eval]

theorem preserves (body : Expr) (ecx eax : Word) :
    execute ecx (compile body) eax = some (eval ecx body) := by
  rw [compile, execute_lower]
  rfl

end Zeo.X64
