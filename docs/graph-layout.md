# Graph layout

The Studio layout is deterministic and has no external dependency. It is an
overview, not a general graph-drawing engine.

## Layers

Inputs are the nodes with no declared inputs. Each other node is placed one layer
after the maximum layer of its declared inputs, computed with Kahn’s algorithm.
Cycles cannot occur in a committed graph.

## Ordering

Nodes within a layer are initially sorted by label and id. Two barycenter sweeps
reduce crossings:

1. forward: order a layer by the average row of its declared inputs in the
   previous layer;
2. backward: order by the average row of its dependents in the next layer.

Scores are deterministic; missing neighbours are ignored. Ties fall back to label
and id. The result is stable for the same graph and viewport.

## Geometry

* node: 160 × 60 CSS units in graph space;
* horizontal gap: 52;
* vertical gap: 26;
* margins: 38.

Edges run from a source’s right center to a target’s left center using a cubic
Bezier. Observed edges are solid; latent declared edges are dashed and can be
hidden. Edges whose endpoints are both in the last affected closure are amber.

The SVG uses a `viewBox`; **Fit** selects the full graph bounds. Wheel zoom and
pointer pan only change the viewBox, so no layout is recomputed during
interaction. The last affected closure, cache hits and selection are classes on
the node groups, not colors baked into the graph data.

## Search

The filter field dims nodes whose label or recipe does not contain the query
(case-insensitive) and dims edges touching a dimmed node. Escape clears it. The
hint reports the number of matching nodes.

## Scale

At the 4,096-node limit the SVG becomes large and panning is expected; there is
no virtualisation. The demo graphs are small. Layout work is O(V+E) per render,
and the UI re-renders after a state refresh, not on every animation frame.

## Why not force-directed?

Force layouts depend on iteration order and floating-point history, are harder to
test deterministically and can jitter when values change. Layered placement
matches the DAG semantics and makes observed vs latent edges legible.
