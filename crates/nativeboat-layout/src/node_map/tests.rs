use super::*;

#[test]
fn node_maps_hold_insert_replace_and_remove_like_ordered_maps() {
    let mut map = NodeMap::new();
    let mut model = alloc::collections::BTreeMap::new();
    assert_eq!(map.get(&NodeId(1)), None);
    assert_eq!(map.remove(&NodeId(1)), None);
    // A pseudo-random order of inserts and removals, with ids that collide
    // in small tables, keeps the same entries as an ordered map.
    let mut seed = 7u32;
    for step in 0..20_000u32 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let node = NodeId((seed >> 8) % 3_000);
        if seed.is_multiple_of(3) {
            assert_eq!(map.remove(&node), model.remove(&node), "step {step}");
        } else {
            assert_eq!(
                map.insert(node, step),
                model.insert(node, step),
                "step {step}"
            );
        }
        assert_eq!(map.len(), model.len());
    }
    for node in 0..3_000 {
        let node = NodeId(node);
        assert_eq!(map.get(&node), model.get(&node));
        assert_eq!(map.contains_key(&node), model.contains_key(&node));
    }
    let mut entries: Vec<(NodeId, u32)> = (&map)
        .into_iter()
        .map(|(node, value)| (*node, *value))
        .collect();
    entries.sort_unstable();
    let expected: Vec<(NodeId, u32)> = model.iter().map(|(node, value)| (*node, *value)).collect();
    assert_eq!(entries, expected);
    let copy = map.clone();
    map.clear();
    assert_eq!(
        (map.len(), map.iter().count(), map.get(&expected[0].0)),
        (0, 0, None)
    );
    assert_eq!(copy.len(), expected.len());
    map.insert(NodeId(5), 1);
    assert_eq!(alloc::format!("{map:?}"), "{NodeId(5): 1}");
}
