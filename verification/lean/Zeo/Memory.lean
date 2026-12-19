namespace Zeo.Memory

/-- Initialized activation-local storage. The index identifies the owning binding. -/
structure Allocation (owner : Nat) (α : Type) where
  contents : α

namespace Allocation

def create (owner : Nat) (value : α) : Allocation owner α := ⟨value⟩

/-- A write changes the contents while retaining the live allocation and its owner. -/
def replace (_ : Allocation owner α) (value : α) : Allocation owner α := ⟨value⟩

@[simp] theorem contents_create (owner : Nat) (value : α) :
    (create owner value).contents = value := rfl

@[simp] theorem contents_replace (cell : Allocation owner α) (value : α) :
    (cell.replace value).contents = value := rfl

end Allocation
end Zeo.Memory
