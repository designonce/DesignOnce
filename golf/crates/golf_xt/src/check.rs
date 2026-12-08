/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::file::XtFile;
use crate::schema::FieldType;
use crate::schema::class_members;
use crate::value::Array;
use crate::value::Value;

/// What [`XtFile::check_pointers`] found: every non-null pointer, whether it reaches a node, and
/// whether that node's type is one the field's pointer class allows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PointerCheck {
    /// Non-null pointers.
    pub pointers: usize,
    /// Pointers to an index no node has.
    pub unresolved: Vec<BadPointer>,
    /// Pointers to a node whose type the field's class does not allow.
    pub wrong_class: Vec<BadPointer>,
    /// Pointers whose class, or whose target's type, the base schema does not define, so the
    /// class could not be checked.
    pub unchecked: usize,
}

impl PointerCheck {
    /// Whether every pointer reached a node of a type its class allows. Pointers that could not
    /// be checked do not count against it.
    pub fn passed(&self) -> bool {
        self.unresolved.is_empty() && self.wrong_class.is_empty()
    }
}

/// One pointer that failed the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadPointer {
    /// The index of the node holding the pointer.
    pub node: u32,
    /// The name of the pointer field.
    pub field: String,
    /// The node index the pointer holds.
    pub target: u32,
    /// The type of the node pointed to, when there is one.
    pub target_type: Option<u16>,
    /// The field's pointer class: a node class (1000 and up) or a node type code. See
    /// [`FieldDef::class`](crate::FieldDef::class).
    pub class: u16,
}

impl XtFile {
    /// Checks every non-null pointer field: that it reaches a node, and that the node's type is
    /// one its class allows, where the class is a node type or a class of the base schema and the
    /// target's type is in the base schema.
    pub fn check_pointers(&self) -> PointerCheck {
        let mut check = PointerCheck::default();
        for node in self.nodes() {
            for (field, value) in node.fields() {
                if field.ty != FieldType::Pointer {
                    continue;
                }
                let targets: &[u32] = match value {
                    Value::Pointer(target) => std::slice::from_ref(target),
                    Value::Array(Array::Pointers(targets)) => targets,
                    _ => &[],
                };
                for &target in targets.iter().filter(|&&target| target != 0) {
                    check.pointers += 1;
                    let bad = |target_type| BadPointer {
                        node: node.index(),
                        field: field.name.to_string(),
                        target,
                        target_type,
                        class: field.class,
                    };
                    let Some(found) = self.node(target) else {
                        check.unresolved.push(bad(None));
                        continue;
                    };
                    let found_type = found.type_code();
                    match allowed(field.class, found_type) {
                        Some(true) => {}
                        Some(false) => check.wrong_class.push(bad(Some(found_type))),
                        None => check.unchecked += 1,
                    }
                }
            }
        }
        check
    }
}

/// Whether a pointer of this class may point to this type; `None` when that is not known.
fn allowed(class: u16, target_type: u16) -> Option<bool> {
    if class == 0 || crate::sch_13006::base_def(target_type).is_none() {
        return None;
    }
    if class < 1000 {
        return crate::sch_13006::base_def(class).map(|_| class == target_type);
    }
    class_members(class).map(|members| members.contains(&target_type))
}
