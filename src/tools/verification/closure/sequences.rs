use super::{Closure, Failure, emit};
use crate::aggregate::Shape;
use crate::check::{ArrayIndex, Expression, ExpressionKind as E, Type};
use crate::memory::Operation as Op;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct ArrayAccesses {
    viewed: BTreeMap<usize, usize>,
    written: BTreeSet<usize>,
}

impl Closure<'_> {
    pub fn array_parts(&self, ty: Type) -> Option<(Type, usize)> {
        match self.shape(ty)? {
            Shape::Array { element, length } => Some((*element, *length)),
            _ => None,
        }
    }

    pub fn slice_element(&self, ty: Type) -> Option<Type> {
        // The compiler's type accessor assumes every aggregate key is resolved.
        self.shape(ty)?;
        self.program
            .types
            .slice_parts(ty)
            .and_then(|(element, mutable)| (!mutable).then_some(element))
    }

    pub(super) fn is_size(&self, ty: Type) -> bool {
        ty == Type::Integer(crate::arithmetic::integer::Integer {
            signed: false,
            bits: self.project.settings.pointer_bits,
            index: true,
        })
    }

    pub(super) fn visit_value_type(&mut self, ty: Type) -> Result<(), Failure> {
        if let Some(element) = self.slice_element(ty) {
            self.visit_type(element)?;
            let Type::Aggregate(key) = ty else {
                unreachable!("checked slice")
            };
            if self.visited_types.insert(key) {
                self.types.push(key);
            }
            Ok(())
        } else {
            self.visit_type(ty)
        }
    }

    pub(super) fn array_literal(
        &mut self,
        fields: &[(usize, Expression)],
        element: Type,
        length: usize,
    ) -> Result<(), Failure> {
        if fields.len() != length {
            return Err(self.error("incorrect checked array literal length"));
        }
        for (position, (index, value)) in fields.iter().enumerate() {
            if *index != position || value.ty != element {
                return Err(self.error("unresolved checked array element"));
            }
            self.expression(value)?;
        }
        Ok(())
    }

    pub(super) fn array_index(
        &mut self,
        base: &Expression,
        index: &Expression,
        site: &ArrayIndex,
        result: Type,
    ) -> Result<(), Failure> {
        let previous = std::mem::replace(&mut self.at, site.offset);
        if self.array_parts(base.ty) != Some((result, site.length))
            || !matches!(index.ty, Type::Integer(_))
        {
            return Err(self.error("unresolved checked array index"));
        }
        let mut root = base;
        while let E::Field(record, _) = &root.kind {
            root = record;
        }
        if !matches!(
            root.kind,
            E::Local(_)
                | E::Aggregate(_)
                | E::Repeat(..)
                | E::Call(..)
                | E::If { .. }
                | E::Match { .. }
                | E::Deref(_)
        ) {
            return Err(
                self.error("array indexing requires an owned local, plain field or array value")
            );
        }
        self.expression(base)?;
        self.expression(index)?;
        self.at = previous;
        Ok(())
    }

    pub(super) fn sequence_assignment(&mut self, destination: &Expression) -> Result<(), Failure> {
        if self.slice_element(destination.ty).is_some() {
            return Err(self.error("assignment to a read-only slice binding is unsupported"));
        }
        let base = match &destination.kind {
            E::Index(base, ..) => base,
            _ => destination,
        };
        let function = *self.active_calls.last().expect("current function");
        let mut root = base;
        while let E::Field(parent, _) = &root.kind {
            root = parent;
        }
        if let E::Deref(reference) = &root.kind
            && !self
                .resolve_borrow(function, reference)
                .is_some_and(|loan| loan.exclusive)
        {
            return Err(self.error("borrowed writes require an exclusive local borrow"));
        }
        let (binding, _) = self.place(function, base).ok_or_else(|| {
            self.error("assignment requires an owned local, its plain struct field or an array element of either")
        })?;
        self.array_accesses.written.insert(binding);
        Ok(())
    }

    pub(super) fn check_array_accesses(&mut self) -> Result<(), Failure> {
        for (&binding, &offset) in &self.array_accesses.viewed {
            if self.array_accesses.written.contains(&binding) {
                self.at = offset;
                return Err(self.error(
                    "read-only slice backing array must remain unchanged throughout the function",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn sequence_operation(
        &mut self,
        op: Op,
        args: &[Expression],
        result: Type,
    ) -> Result<(), Failure> {
        match (op, args) {
            (Op::SliceFromArray { length, mutable: false }, [reference]) => {
                let Some(base) = emit::shared_array_borrow(reference) else {
                    return Err(self.error("read-only slice requires a direct shared borrow of an owned local array"));
                };
                let E::Local(binding) = base.kind else {
                    return Err(self.error("read-only slice requires a direct shared borrow of an owned local array"));
                };
                let Some((element, array_len)) = self.array_parts(base.ty) else {
                    return Err(self.error("unresolved read-only slice backing array"));
                };
                if array_len != length
                    || self.slice_element(result) != Some(element)
                    || !matches!(self.shape(reference.ty), Some(Shape::Reference { inner, mutable: false }) if *inner == base.ty)
                {
                    return Err(self.error("unresolved read-only slice provenance"));
                }
                self.array_accesses.viewed.entry(binding).or_insert(self.at);
                self.expression(base)
            }
            (Op::Length, [slice]) if self.slice_element(slice.ty).is_some() && self.is_size(result) => {
                self.expression(slice)
            }
            (Op::Subslice, [slice, start, count])
                if self.slice_element(slice.ty).is_some() && slice.ty == result
                    && self.is_size(start.ty) && self.is_size(count.ty) =>
            {
                for argument in args {
                    self.expression(argument)?;
                }
                Ok(())
            }
            _ => Err(self.error("unsupported memory operation; only slices from owned arrays, read-only subslice and slice length are supported")),
        }
    }
}
