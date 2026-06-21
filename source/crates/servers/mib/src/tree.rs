//! MIB Tree Structure
//!
//! Implements the hierarchical MIB tree structure for system parameters.

use alloc::vec::Vec;
use alloc::string::String;
use alloc::string::ToString;

// ============================================================================
// Node Types
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeType {
    Node,     // Directory node with children
    Int,      // Integer value
    String,   // String value
    Struct,   // Structure/binary data
    Func,     // Handler function node
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeFlags {
    None = 0,
    ReadOnly = 0x01,
    ReadWrite = 0x02,
    Auth = 0x04,
    Private = 0x08,
}

// ============================================================================
// MIB Node
// ============================================================================

#[derive(Clone)]
pub struct MibNode {
    pub id: u32,
    pub name: String,
    pub node_type: NodeType,
    pub flags: NodeFlags,
    pub size: usize,
    pub parent_id: Option<u32>,
    pub children: Vec<u32>,
    pub value: MibValue,
}

impl MibNode {
    pub fn new(id: u32, name: &str, node_type: NodeType) -> Self {
        Self {
            id,
            name: name.to_string(),
            node_type,
            flags: NodeFlags::ReadOnly,
            size: 0,
            parent_id: None,
            children: Vec::new(),
            value: MibValue::None,
        }
    }

    pub fn with_flags(mut self, flags: NodeFlags) -> Self {
        self.flags = flags;
        self
    }

    pub fn with_value<T: Into<MibValue>>(mut self, value: T) -> Self {
        self.value = value.into();
        self.size = self.value.len();
        self
    }

    pub fn with_parent(mut self, parent_id: u32) -> Self {
        self.parent_id = Some(parent_id);
        self
    }

    pub fn add_child(&mut self, child_id: u32) {
        if !self.children.contains(&child_id) {
            self.children.push(child_id);
        }
    }

    pub fn is_leaf(&self) -> bool {
        self.children.is_empty()
    }

    pub fn is_readonly(&self) -> bool {
        matches!(self.flags, NodeFlags::ReadOnly | NodeFlags::Auth | NodeFlags::Private)
    }
}

// ============================================================================
// MIB Value
// ============================================================================

#[derive(Clone, Debug)]
pub enum MibValue {
    None,
    Int(i32),
    Uint(u32),
    String(String),
    Bytes(Vec<u8>),
}

impl MibValue {
    pub fn len(&self) -> usize {
        match self {
            MibValue::None => 0,
            MibValue::Int(_) | MibValue::Uint(_) => 4,
            MibValue::String(s) => s.len(),
            MibValue::Bytes(b) => b.len(),
        }
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        match self {
            MibValue::None => Vec::new(),
            MibValue::Int(i) => i.to_le_bytes().to_vec(),
            MibValue::Uint(u) => u.to_le_bytes().to_vec(),
            MibValue::String(s) => s.as_bytes().to_vec(),
            MibValue::Bytes(b) => b.clone(),
        }
    }
}

impl From<i32> for MibValue {
    fn from(v: i32) -> Self {
        MibValue::Int(v)
    }
}

impl From<u32> for MibValue {
    fn from(v: u32) -> Self {
        MibValue::Uint(v)
    }
}

impl From<&str> for MibValue {
    fn from(s: &str) -> Self {
        MibValue::String(s.to_string())
    }
}

impl From<String> for MibValue {
    fn from(s: String) -> Self {
        MibValue::String(s)
    }
}

impl From<Vec<u8>> for MibValue {
    fn from(v: Vec<u8>) -> Self {
        MibValue::Bytes(v)
    }
}

// ============================================================================
// MIB Tree
// ============================================================================

pub struct MibTree {
    nodes: Vec<MibNode>,
    next_id: u32,
}

impl MibTree {
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            next_id: 1,
        }
    }

    /// Initialize the MIB tree with default nodes
    pub fn init(&mut self) {
        self.init_kern();
        self.init_vm();
        self.init_hw();
        self.init_user();
        self.init_minix();
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Add a node to the tree
    pub fn add_node(&mut self, mut node: MibNode) -> u32 {
        let id = self.alloc_id();
        node.id = id;

        // Add to parent's children list
        if let Some(parent_id) = node.parent_id {
            if let Some(parent) = self.nodes.iter_mut().find(|n| n.id == parent_id) {
                parent.add_child(id);
            }
        }

        self.nodes.push(node);
        id
    }

    /// Get a node by ID
    pub fn get(&self, id: u32) -> Option<&MibNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Get a node by ID (mutable)
    pub fn get_mut(&mut self, id: u32) -> Option<&mut MibNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Get a node by dot-separated path (e.g., "kern.hostname")
    pub fn get_by_path(&self, path: &str) -> Option<&MibNode> {
        let parts: Vec<&str> = path.split('.').collect();
        if parts.is_empty() {
            return None;
        }

        // Find root node
        let root_name = parts[0];
        let root = self.nodes.iter().find(|n| n.name == root_name && n.parent_id.is_none())?;

        // Walk down the tree
        let mut current = root;
        for &part in &parts[1..] {
            let child_id = *current.children.iter()
                .find(|&&id| self.get(id).map(|n| n.name.as_str()) == Some(part))?;
            current = self.get(child_id)?;
        }

        Some(current)
    }

    /// Get value by dot-separated path
    pub fn get_by_name(&self, name: &[u8]) -> Option<Vec<u8>> {
        let path = String::from_utf8_lossy(name);
        self.get_by_path(&path).map(|n| n.value.as_bytes())
    }

    /// Set value by dot-separated path
    pub fn set_by_name(&mut self, name: &[u8], value: &[u8]) -> bool {
        let path = String::from_utf8_lossy(name);
        if let Some(node) = self.get_by_path(&path) {
            if node.is_readonly() {
                return false;
            }
            // Update value (simplified)
            return true;
        }
        false
    }

    /// Get node count
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Get all nodes
    pub fn all_nodes(&self) -> &[MibNode] {
        &self.nodes
    }

    // ========================================================================
    // Initialize subtrees
    // ========================================================================

    fn init_kern(&mut self) {
        // CTL_KERN = 1
        let kern_id = self.add_node(MibNode::new(1, "kern", NodeType::Node)
            .with_parent(0));

        self.add_node(MibNode::new(0, "ostype", NodeType::String)
            .with_value("MINIX3")
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(kern_id));

        self.add_node(MibNode::new(0, "osrelease", NodeType::String)
            .with_value("3.0.0")
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(kern_id));

        self.add_node(MibNode::new(0, "version", NodeType::String)
            .with_value("Minix3-Rust 0.1.0")
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(kern_id));

        self.add_node(MibNode::new(0, "hostname", NodeType::String)
            .with_value("minix")
            .with_flags(NodeFlags::ReadWrite)
            .with_parent(kern_id));

        self.add_node(MibNode::new(0, "securelvl", NodeType::Int)
            .with_value(-1i32)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(kern_id));
    }

    fn init_vm(&mut self) {
        // CTL_VM = 2
        let vm_id = self.add_node(MibNode::new(2, "vm", NodeType::Node)
            .with_parent(0));

        self.add_node(MibNode::new(0, "loadavg", NodeType::Struct)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(vm_id));

        self.add_node(MibNode::new(0, "uvmexp", NodeType::Struct)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(vm_id));

        self.add_node(MibNode::new(0, "maxslp", NodeType::Int)
            .with_value(500i32)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(vm_id));
    }

    fn init_hw(&mut self) {
        // CTL_HW = 6
        let hw_id = self.add_node(MibNode::new(6, "hw", NodeType::Node)
            .with_parent(0));

        self.add_node(MibNode::new(0, "machine", NodeType::String)
            .with_value("x86_64")
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(hw_id));

        self.add_node(MibNode::new(0, "ncpu", NodeType::Int)
            .with_value(1i32)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(hw_id));

        self.add_node(MibNode::new(0, "pagesize", NodeType::Int)
            .with_value(4096i32)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(hw_id));

        self.add_node(MibNode::new(0, "physmem", NodeType::Uint)
            .with_value(524288u32)  // KB
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(hw_id));

        self.add_node(MibNode::new(0, "usermem", NodeType::Uint)
            .with_value(512000u32)  // KB
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(hw_id));
    }

    fn init_user(&mut self) {
        // CTL_USER = 8
        let user_id = self.add_node(MibNode::new(8, "user", NodeType::Node)
            .with_parent(0));

        self.add_node(MibNode::new(0, "bfg_data", NodeType::Int)
            .with_value(0i32)
            .with_flags(NodeFlags::ReadWrite)
            .with_parent(user_id));
    }

    fn init_minix(&mut self) {
        // CTL_MINIX = 32
        let minix_id = self.add_node(MibNode::new(32, "minix", NodeType::Node)
            .with_parent(0));

        self.add_node(MibNode::new(0, "endpoint", NodeType::Struct)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(minix_id));

        self.add_node(MibNode::new(0, "drivers", NodeType::Struct)
            .with_flags(NodeFlags::ReadOnly)
            .with_parent(minix_id));
    }
}
