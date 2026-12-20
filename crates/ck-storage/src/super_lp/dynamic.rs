use super::valid_name;
use ck_common::{CkError, CkResult};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "op")]
pub enum DynamicPartitionOp {
    RemoveAllGroups,
    AddGroup { name: String, size: u64 },
    ResizeGroup { name: String, size: u64 },
    RemoveGroup { name: String },
    Add { name: String, group: String },
    Move { name: String, group: String },
    Resize { name: String, size: u64 },
    Remove { name: String },
}

pub fn parse_dynamic_partitions_op_list(text: &str) -> CkResult<Vec<DynamicPartitionOp>> {
    use DynamicPartitionOp::*;
    let mut ops = Vec::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let err = || {
            CkError::invalid_format(
                "dynamic_partitions_op_list",
                format!("invalid operation on line {}", i + 1),
            )
        };
        let line = line.split_once('#').map_or(line, |(s, _)| s);
        let tokens: Vec<_> = line.split_whitespace().collect();
        let name = |s: &str| {
            if valid_name(s) {
                Ok(s.to_string())
            } else {
                Err(err())
            }
        };
        let size = |s: &str| s.parse::<u64>().map_err(|_| err());
        ops.push(match tokens.as_slice() {
            [] => continue,
            ["remove_all_groups"] => RemoveAllGroups,
            ["add_group", n, s] => AddGroup {
                name: name(n)?,
                size: size(s)?,
            },
            ["resize_group", n, s] => ResizeGroup {
                name: name(n)?,
                size: size(s)?,
            },
            ["remove_group", n] => RemoveGroup { name: name(n)? },
            ["add", n, g] => Add {
                name: name(n)?,
                group: name(g)?,
            },
            ["move", n, g] => Move {
                name: name(n)?,
                group: name(g)?,
            },
            ["resize", n, s] => Resize {
                name: name(n)?,
                size: size(s)?,
            },
            ["remove", n] => Remove { name: name(n)? },
            _ => return Err(err()),
        });
    }
    Ok(ops)
}

impl fmt::Display for DynamicPartitionOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use DynamicPartitionOp::*;
        match self {
            RemoveAllGroups => f.write_str("remove_all_groups"),
            AddGroup { name, size } => write!(f, "add_group {name} {size}"),
            ResizeGroup { name, size } => write!(f, "resize_group {name} {size}"),
            RemoveGroup { name } => write!(f, "remove_group {name}"),
            Add { name, group } => write!(f, "add {name} {group}"),
            Move { name, group } => write!(f, "move {name} {group}"),
            Resize { name, size } => write!(f, "resize {name} {size}"),
            Remove { name } => write!(f, "remove {name}"),
        }
    }
}

pub fn generate_dynamic_partitions_op_list(ops: &[DynamicPartitionOp]) -> CkResult<String> {
    use DynamicPartitionOp::*;
    ops.iter()
        .map(|op| {
            let valid = match op {
                RemoveAllGroups => true,
                AddGroup { name, .. }
                | ResizeGroup { name, .. }
                | RemoveGroup { name }
                | Resize { name, .. }
                | Remove { name } => valid_name(name),
                Add { name, group } | Move { name, group } => valid_name(name) && valid_name(group),
            };
            if !valid {
                return Err(CkError::InvalidArgument(
                    "invalid dynamic partition or group name".into(),
                ));
            }
            Ok(format!("{op}\n"))
        })
        .collect()
}
