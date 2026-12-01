//! Minimal Mermaid flowchart parsing for assistant messages.
//!
//! Supports the common `graph`/`flowchart` subset: node shapes (`[]`, `()`,
//! `{}`, `(())`), arrowed edges (`-->`, `-.->`, `==>`) and plain links
//! (`---`, `--`, no arrowhead), and `|label|` edge text. Anything outside
//! that subset parses as `None` so the caller can fall back to rendering the
//! source as a code block.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowDirection {
    TopDown,
    BottomUp,
    LeftRight,
    RightLeft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeShape {
    Box,
    Rounded,
    Decision,
    Circle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: NodeShape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowEdge {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub dotted: bool,
    /// False for plain `---`/`--` links, which carry no arrowhead.
    pub arrow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flowchart {
    pub direction: FlowDirection,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
}

/// One node in depth order, with the edge that first reached it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowRow {
    pub node: usize,
    pub depth: usize,
    pub via: Option<usize>,
}

/// Beyond this many nodes (or edges) the chart falls back to a code block:
/// the row layout is O(V·E) per render and unbounded graphs stall the feed.
const MERMAID_NODE_CAP: usize = 64;
const MERMAID_EDGE_CAP: usize = 160;

pub fn parse_flowchart(source: &str) -> Option<Flowchart> {
    let mut lines = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("%%"));

    let header_line = lines.next()?;
    let (header, remainder) = match header_line.split_once(';') {
        Some((header, remainder)) => (header, Some(remainder)),
        None => (header_line, None),
    };
    let direction = header_direction(header)?;
    let mut body = String::new();
    if let Some(remainder) = remainder {
        body.push_str(remainder);
        body.push('\n');
    }
    for line in lines {
        body.push_str(line);
        body.push('\n');
    }

    let mut chart = Flowchart {
        direction,
        nodes: Vec::new(),
        edges: Vec::new(),
    };

    for statement in body.split([';', '\n']) {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        if ignored_statement(statement) {
            continue;
        }
        if statement.starts_with("subgraph") {
            return None;
        }
        if parse_statement(statement, &mut chart).is_none() {
            return None;
        }
        if chart.nodes.len() > MERMAID_NODE_CAP || chart.edges.len() > MERMAID_EDGE_CAP {
            return None;
        }
    }

    if chart.nodes.is_empty() {
        return None;
    }
    Some(chart)
}

fn header_direction(header: &str) -> Option<FlowDirection> {
    let mut parts = header.split_whitespace();
    let keyword = parts.next()?;
    if keyword != "graph" && keyword != "flowchart" {
        return None;
    }
    let direction = parts.next().unwrap_or("TD");
    Some(match direction {
        "TD" | "TB" => FlowDirection::TopDown,
        "BT" => FlowDirection::BottomUp,
        "LR" => FlowDirection::LeftRight,
        "RL" => FlowDirection::RightLeft,
        _ => return None,
    })
}

fn ignored_statement(statement: &str) -> bool {
    let trimmed = statement.trim();
    // `end` closes a subgraph only as a bare keyword; a node id like
    // `endpoint` must still parse.
    if trimmed.eq_ignore_ascii_case("end") {
        return true;
    }
    const PREFIXES: [&str; 8] = [
        "classDef",
        "class ",
        "style ",
        "linkStyle",
        "click ",
        "direction ",
        "accTitle",
        "accDescr",
    ];
    PREFIXES.iter().any(|prefix| statement.starts_with(prefix))
}

fn parse_statement(statement: &str, chart: &mut Flowchart) -> Option<()> {
    let chars: Vec<char> = statement.chars().collect();
    let (spec, mut pos) = parse_node(&chars, 0)?;
    let first = upsert_node(chart, spec);

    let mut current = first;
    let mut hop = 0usize;
    loop {
        pos = skip_spaces(&chars, pos);
        if pos >= chars.len() {
            break;
        }
        let (dotted, arrow, next) = parse_arrow(&chars, pos)?;
        pos = next;
        let (label, next) = parse_edge_label(&chars, pos);
        pos = next;
        let (spec, next) = parse_node(&chars, pos)?;
        pos = next;
        let target = upsert_node(chart, spec);
        chart.edges.push(FlowEdge {
            from: current,
            to: target,
            label,
            dotted,
            arrow,
        });
        current = target;
        hop += 1;
        if hop > 128 {
            return None;
        }
    }
    Some(())
}

fn upsert_node(chart: &mut Flowchart, spec: NodeSpec) -> usize {
    if let Some(index) = chart.nodes.iter().position(|node| node.id == spec.id) {
        if spec.explicit {
            chart.nodes[index].label = spec.label;
            chart.nodes[index].shape = spec.shape;
        }
        index
    } else {
        chart.nodes.push(FlowNode {
            id: spec.id,
            label: spec.label,
            shape: spec.shape,
        });
        chart.nodes.len() - 1
    }
}

struct NodeSpec {
    id: String,
    label: String,
    shape: NodeShape,
    explicit: bool,
}

fn parse_node(chars: &[char], start: usize) -> Option<(NodeSpec, usize)> {
    let mut pos = skip_spaces(chars, start);
    let id_start = pos;
    while pos < chars.len() && (chars[pos].is_alphanumeric() || chars[pos] == '_') {
        pos += 1;
    }
    if pos == id_start {
        return None;
    }
    let id: String = chars[id_start..pos].iter().collect();
    let mut spec = NodeSpec {
        id: id.clone(),
        label: id,
        shape: NodeShape::Box,
        explicit: false,
    };
    if pos >= chars.len() || !matches!(chars[pos], '[' | '(' | '{' | '>') {
        return Some((spec, pos));
    }
    let close = match chars[pos] {
        '[' | '>' => ']',
        '(' => ')',
        _ => '}',
    };
    let shape_char = chars[pos];
    // `[[`, `((`, `{{` keep the label past the doubled opener; the scan below
    // still starts at the first opener so depth pairing stays symmetric.
    let mut body_start = pos + 1;
    let doubled = chars.get(pos + 1) == Some(&shape_char);
    if doubled {
        body_start = pos + 2;
    }
    // Stadium/capsule `([ ... ])`.
    let stadium = shape_char == '(' && chars.get(body_start) == Some(&'[');
    if stadium {
        body_start += 1;
    }
    let mut depth = 1usize;
    let mut end = pos + 1;
    while end < chars.len() {
        let ch = chars[end];
        if ch == shape_char || (stadium && ch == '[') {
            depth += 1;
        } else if ch == close || (stadium && ch == ']') {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        end += 1;
    }
    if end >= chars.len() {
        return None;
    }
    let mut body_end = end;
    if stadium && body_end > body_start && chars[body_end - 1] == ']' {
        body_end -= 1;
    } else if doubled && body_end > body_start && chars[body_end - 1] == close {
        body_end -= 1;
    }
    let mut label: String = chars[body_start..body_end].iter().collect();
    if label.len() >= 2 && label.starts_with('"') && label.ends_with('"') {
        label = label[1..label.len() - 1].to_string();
    }
    spec.label = label.trim().to_string();
    spec.shape = match (shape_char, close) {
        ('{', '}') => NodeShape::Decision,
        ('(', ')') => NodeShape::Rounded,
        ('>', ']') => NodeShape::Box,
        _ => NodeShape::Box,
    };
    if doubled && chars.get(pos) == Some(&'(') {
        spec.shape = NodeShape::Circle;
    }
    spec.explicit = true;
    Some((spec, end + 1))
}

fn parse_arrow(chars: &[char], start: usize) -> Option<(bool, bool, usize)> {
    let end = (start + 5).min(chars.len());
    let window: String = chars[start..end].iter().collect();
    for (pattern, dotted, arrow) in [
        ("-.->", true, true),
        ("==>", false, true),
        ("-->", false, true),
        ("---", false, false),
        ("--", false, false),
    ] {
        if window.starts_with(pattern) {
            return Some((dotted, arrow, start + pattern.len()));
        }
    }
    None
}

fn parse_edge_label(chars: &[char], start: usize) -> (Option<String>, usize) {
    let mut pos = skip_spaces(chars, start);
    if chars.get(pos) != Some(&'|') {
        return (None, pos);
    }
    pos += 1;
    let label_start = pos;
    while pos < chars.len() && chars[pos] != '|' {
        pos += 1;
    }
    if pos >= chars.len() {
        return (None, start);
    }
    let label: String = chars[label_start..pos].iter().collect();
    let label = label.trim();
    let label = if label.is_empty() {
        None
    } else {
        Some(label.to_string())
    };
    (label, pos + 1)
}

fn skip_spaces(chars: &[char], start: usize) -> usize {
    let mut pos = start;
    while pos < chars.len() && chars[pos].is_whitespace() {
        pos += 1;
    }
    pos
}

/// Depth-first tree layout: roots first, keeping each subtree grouped under its parent.
pub fn layout(chart: &Flowchart) -> Vec<FlowRow> {
    let count = chart.nodes.len();
    let mut incoming = vec![0usize; count];
    for edge in &chart.edges {
        incoming[edge.to] += 1;
    }
    let mut visited = vec![false; count];
    let mut stack: Vec<(usize, usize, Option<usize>)> = (0..count)
        .rev()
        .filter(|&index| incoming[index] == 0)
        .map(|index| (index, 0, None))
        .collect();
    if stack.is_empty() && count > 0 {
        stack.push((0, 0, None));
    }
    let mut rows = Vec::new();
    while let Some((node, depth, via)) = stack.pop() {
        if visited[node] {
            continue;
        }
        visited[node] = true;
        rows.push(FlowRow { node, depth, via });
        let children: Vec<(usize, usize, Option<usize>)> = chart
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| edge.from == node && !visited[edge.to])
            .map(|(index, edge)| (edge.to, depth + 1, Some(index)))
            .collect();
        for child in children.into_iter().rev() {
            stack.push(child);
        }
    }
    for (index, visited) in visited.iter().enumerate() {
        if !visited {
            rows.push(FlowRow {
                node: index,
                depth: 0,
                via: None,
            });
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::{layout, parse_flowchart, FlowDirection, NodeShape};

    #[test]
    fn parses_a_chain_with_labels_and_shapes() {
        let chart = parse_flowchart(
            "graph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C(Run)\n  B -->|no| D((Wait))",
        )
        .expect("flowchart parses");
        assert_eq!(chart.direction, FlowDirection::TopDown);
        assert_eq!(chart.nodes.len(), 4);
        assert_eq!(chart.nodes[0].label, "Start");
        assert_eq!(chart.nodes[1].shape, NodeShape::Decision);
        assert_eq!(chart.nodes[2].shape, NodeShape::Rounded);
        assert_eq!(chart.nodes[3].shape, NodeShape::Circle);
        assert_eq!(chart.edges.len(), 3);
        assert_eq!(chart.edges[1].label.as_deref(), Some("yes"));
    }

    #[test]
    fn parses_inline_arrows_and_dotted_edges() {
        let chart = parse_flowchart("flowchart LR; A-->B-.->C").expect("parses");
        assert_eq!(chart.direction, FlowDirection::LeftRight);
        assert_eq!(chart.edges.len(), 2);
        assert!(!chart.edges[0].dotted);
        assert!(chart.edges[0].arrow);
        assert!(chart.edges[1].dotted);
    }

    #[test]
    fn node_ids_matching_keywords_still_parse() {
        let chart = parse_flowchart("flowchart TD\nendpoint --> end").expect("parses");
        assert_eq!(chart.nodes.len(), 2);
        assert!(chart.edges[0].arrow);
    }

    #[test]
    fn plain_links_render_without_an_arrowhead() {
        let chart = parse_flowchart("flowchart LR\nA --- B\nC --> D").expect("parses");
        assert!(!chart.edges[0].arrow);
        assert!(chart.edges[1].arrow);
    }

    #[test]
    fn layout_orders_roots_then_children_and_reports_the_edge() {
        let chart = parse_flowchart("graph TD\nA --> B\nA --> C\nB --> D").expect("parses");
        let rows = layout(&chart);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].node, 0);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[1].depth, 1);
        assert!(rows[1].via.is_some());
        let d = rows.iter().find(|row| row.node == 3).unwrap();
        assert_eq!(d.depth, 2);
    }

    #[test]
    fn rejects_unsupported_or_malformed_diagrams() {
        assert!(parse_flowchart("sequenceDiagram\nA->>B: hi").is_none());
        assert!(parse_flowchart("graph TD\nA --> ").is_none());
        assert!(parse_flowchart("graph TD\nsubgraph one\nA\nend").is_none());
        assert!(parse_flowchart("graph TD\nA <--> B").is_none());
    }

    #[test]
    fn oversized_graphs_fall_back_to_the_code_block() {
        let mut nodes = String::from("graph TD\n");
        for index in 0..70 {
            nodes.push_str(&format!("N{index}[Node {index}]\n"));
        }
        assert!(parse_flowchart(&nodes).is_none());

        let mut edges = String::from("graph TD\nA --> B\n");
        for index in 0..200 {
            edges.push_str(&format!("A --> X{index}\n"));
        }
        assert!(parse_flowchart(&edges).is_none());

        // Exactly at the caps still renders as a diagram.
        let mut at_cap = String::from("graph TD\n");
        for index in 0..32 {
            at_cap.push_str(&format!("N{index} --> M{index}\n"));
        }
        let chart = parse_flowchart(&at_cap).expect("64 nodes/32 edges parse");
        assert_eq!(chart.nodes.len(), 64);
        assert_eq!(chart.edges.len(), 32);
    }

    #[test]
    fn ignores_style_directives() {
        let chart = parse_flowchart(
            "graph TD\nA --> B\nclassDef red fill:#f00\nclass A red\nstyle B fill:#0f0",
        )
        .expect("parses");
        assert_eq!(chart.nodes.len(), 2);
        assert_eq!(chart.edges.len(), 1);
    }

    #[test]
    fn layout_keeps_subtrees_together_in_depth_first_order() {
        let chart = parse_flowchart("graph TD\nA --> B\nA --> C\nB --> D").expect("parses");
        let rows = layout(&chart);
        let ids: Vec<(&str, usize)> = rows
            .iter()
            .map(|row| (chart.nodes[row.node].id.as_str(), row.depth))
            .collect();
        assert_eq!(ids, vec![("A", 0), ("B", 1), ("D", 2), ("C", 1)]);
    }

    #[test]
    fn parses_doubled_and_stadium_node_labels_without_trailing_delimiters() {
        let chart = parse_flowchart("graph TD\nA((Done)) --> B([Ready]) --> C[[Sub]] --> D{{Hex}}")
            .expect("parses");
        let labels: Vec<&str> = chart.nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels, vec!["Done", "Ready", "Sub", "Hex"]);
    }
}
