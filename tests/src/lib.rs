//! Shared property-test generators for the Weave acceptance suite.
//!
//! Everything is deterministic: seeds fully describe a graph and its value
//! stream, so a failing case can be reproduced from the printed seed.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use weave_core::{Graph, NodeId, NodeSpec, Recipe, Value};

/// Small deterministic PRNG (xorshift64*). Not used for security.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Seed the generator. Zero is remapped so the state never sticks.
    pub fn new(seed: u64) -> Self {
        Rng {
            state: if seed == 0 {
                0x9e37_79b9_7f4a_7c15
            } else {
                seed
            },
        }
    }

    /// Next raw value.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Uniform-ish value in `0..bound`.
    pub fn below(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        (self.next_u64() % bound as u64) as usize
    }

    /// True with `percent` percent probability.
    pub fn percent(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }
}

/// A generated DAG plus the ids needed to drive random edits.
#[derive(Clone, Debug)]
pub struct RandomDag {
    /// The graph. Const values are already set; computed nodes are dirty.
    pub graph: Graph,
    /// Editable integer inputs.
    pub int_inputs: Vec<NodeId>,
    /// Editable boolean inputs.
    pub bool_inputs: Vec<NodeId>,
    /// Every computed node, in creation order.
    pub computed: Vec<NodeId>,
}

impl RandomDag {
    /// All declared `const` inputs.
    pub fn all_inputs(&self) -> Vec<NodeId> {
        let mut inputs = self.int_inputs.clone();
        inputs.extend(self.bool_inputs.iter().copied());
        inputs.sort_unstable();
        inputs
    }
}

fn choose_unique(rng: &mut Rng, pool: &[NodeId], count: usize) -> Vec<NodeId> {
    let count = count.min(pool.len());
    let mut indices: Vec<usize> = (0..pool.len()).collect();
    for index in 0..count {
        let swap = index + rng.below(pool.len() - index);
        indices.swap(index, swap);
    }
    indices[..count].iter().map(|index| pool[*index]).collect()
}

/// Build a fresh random acyclic graph.
///
/// Type discipline is maintained by construction: integer constants feed only
/// numeric recipes; boolean constants feed only `select` conditions. This lets
/// the test focus on scheduling, invalidation and full-rebuild equality rather
/// than type errors.
pub fn random_dag(seed: u64) -> RandomDag {
    let mut rng = Rng::new(seed ^ 0x51ed_2701_9e37_79b9);
    let target = 3 + rng.below(30);
    let mut graph = Graph::new();
    let mut int_inputs = Vec::new();
    let mut bool_inputs = Vec::new();
    let mut numeric = Vec::new();
    let mut computed = Vec::new();

    for index in 0..target {
        let label = format!("n{index}");
        let force_int = index < 2;
        let must_compute = index + 1 == target && computed.is_empty();
        if !must_compute && (force_int || rng.percent(30)) {
            let id = graph
                .add(NodeSpec::new(label, Recipe::Const, vec![]).expect("const spec"))
                .expect("add const");
            graph
                .set_value(id, Value::Int(1 + rng.below(5) as i64))
                .expect("set const");
            int_inputs.push(id);
            numeric.push(id);
            continue;
        }
        if !must_compute && rng.percent(22) {
            let id = graph
                .add(NodeSpec::new(label, Recipe::Const, vec![]).expect("bool spec"))
                .expect("add bool");
            graph
                .set_value(id, Value::Bool(rng.percent(50)))
                .expect("set bool");
            bool_inputs.push(id);
            continue;
        }
        if !bool_inputs.is_empty() && numeric.len() >= 2 && rng.percent(35) {
            let condition = bool_inputs[rng.below(bool_inputs.len())];
            let branches = choose_unique(&mut rng, &numeric, 2);
            let id = graph
                .add(
                    NodeSpec::new(
                        label,
                        Recipe::Select,
                        vec![condition, branches[0], branches[1]],
                    )
                    .expect("select spec"),
                )
                .expect("add select");
            computed.push(id);
            numeric.push(id);
            continue;
        }
        // Min/Max keep generated values bounded, so the property test can
        // focus on scheduling rather than arithmetic overflow. Arithmetic
        // coverage lives in the executor and engine unit tests.
        let recipe = if rng.percent(50) {
            Recipe::Min
        } else {
            Recipe::Max
        };
        let count = 1 + rng.below(3.min(numeric.len()));
        let inputs = choose_unique(&mut rng, &numeric, count);
        let id = graph
            .add(NodeSpec::new(label, recipe, inputs).expect("numeric spec"))
            .expect("add numeric");
        computed.push(id);
        numeric.push(id);
    }

    graph.check_invariants().expect("random graph invariants");
    RandomDag {
        graph,
        int_inputs,
        bool_inputs,
        computed,
    }
}

/// The computed part of the observed-dependency closure of `roots`.
pub fn computed_closure(graph: &Graph, roots: &[NodeId]) -> BTreeSet<NodeId> {
    graph
        .propagate(roots)
        .into_iter()
        .filter(|id| {
            graph
                .get(*id)
                .map(|node| !node.recipe().is_input())
                .unwrap_or(false)
        })
        .collect()
}

/// Produce a deterministic list of integer input edits `(id, value)`.
pub fn change_stream(seed: u64, inputs: &[NodeId], steps: usize) -> Vec<(NodeId, i64)> {
    let mut rng = Rng::new(seed ^ 0xa076_1d64_78bd_642f);
    let mut changes = Vec::with_capacity(steps);
    for _ in 0..steps {
        let id = inputs[rng.below(inputs.len())];
        let value = rng.below(41) as i64;
        changes.push((id, value));
    }
    changes
}

/// Deterministic byte stream for parser fuzzing.
pub fn random_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let mut bytes = Vec::with_capacity(len);
    for _ in 0..len {
        bytes.push((rng.next_u64() & 0xff) as u8);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_graphs_are_acyclic_and_typed() {
        for seed in 0..200 {
            let dag = random_dag(seed);
            dag.graph.check_invariants().unwrap();
            assert!(!dag.int_inputs.is_empty());
            assert!(!dag.computed.is_empty(), "seed {seed}");
            for id in dag.all_inputs() {
                assert!(dag.graph.get(id).unwrap().value().is_some());
            }
        }
    }

    #[test]
    fn same_seed_is_reproducible() {
        let a = random_dag(42);
        let b = random_dag(42);
        assert_eq!(a.graph.len(), b.graph.len());
        for (left, right) in a.graph.iter().zip(b.graph.iter()) {
            assert_eq!(left.label(), right.label());
            assert_eq!(left.recipe(), right.recipe());
            assert_eq!(left.inputs(), right.inputs());
            assert_eq!(left.value(), right.value());
        }
    }

    #[test]
    fn change_stream_is_deterministic() {
        let inputs = vec![NodeId::from_raw(1), NodeId::from_raw(2)];
        assert_eq!(change_stream(7, &inputs, 20), change_stream(7, &inputs, 20));
        assert_eq!(change_stream(7, &inputs, 20).len(), 20);
    }
}
