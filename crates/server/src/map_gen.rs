use std::collections::HashMap;
use std::f64::consts::PI;
use serde::{Deserialize, Serialize};
use sim_engine::rng::Rng;
use uuid::Uuid;
use tracing;

pub const MAP_RADIUS_HEXES: u32 = 35;
pub const SAFE_ZONE_RADIUS: u32 = 5;
pub const DMZ_INNER_RADIUS: u32 = 6;
pub const DMZ_OUTER_RADIUS: u32 = 7;
pub const FOB_ZONE_INNER_RADIUS: u32 = 8;
pub const FORWARD_OUTPOST_COUNT_MIN: u32 = 3;
pub const FORWARD_OUTPOST_COUNT_MAX: u32 = 5;
pub const FORWARD_OUTPOST_MIN_RADIUS: u32 = 15;
pub const FORWARD_OUTPOST_MAX_RADIUS: u32 = 20;
pub const SPAWN_SEED_NONCE: u32 = 0x9E37_79B9;

/// Tier of every Tectonic Anchor Vein (Director ruling 2026-12-08: Titanium only).
pub const TECTONIC_ANCHOR_TIER: u8 = 3;

/// One ring band of the ore mix: rings `first_ring..=last_ring`, and each tier's share of
/// the band's veins in per cent (`weights[0]` is T1, `weights[4]` is T5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VeinTierBand {
    pub first_ring: u32,
    pub last_ring: u32,
    pub weights: [u32; 5],
}

/// The ore mix by distance (Director ruling 2026-12-08, World_Map_Design § Ore floors).
/// Tunable. A placed Dynamic Vein's tier is drawn from its ring's band with the Sector's
/// seeded RNG. A zero weight is a floor: T3 never inside ring 15, T4 never inside ring 23,
/// T5 never inside ring 26. No band covers rings 0–5 (the Safe Zone) or ring 35 (the
/// impassable edge). Anchor Veins sit outside this table ([`TECTONIC_ANCHOR_TIER`]).
pub const VEIN_TIER_WEIGHTS_BY_RING: [VeinTierBand; 6] = [
    VeinTierBand { first_ring: 6,  last_ring: 14, weights: [65, 35,  0,  0,  0] },
    VeinTierBand { first_ring: 15, last_ring: 18, weights: [30, 20, 50,  0,  0] },
    VeinTierBand { first_ring: 19, last_ring: 22, weights: [20, 15, 65,  0,  0] },
    VeinTierBand { first_ring: 23, last_ring: 25, weights: [15, 10, 35, 40,  0] },
    VeinTierBand { first_ring: 26, last_ring: 29, weights: [10, 10, 25, 25, 30] },
    VeinTierBand { first_ring: 30, last_ring: 34, weights: [ 8,  7, 20, 20, 45] },
];

/// The ore-mix band holding `ring`, if any.
pub fn vein_tier_band(ring: u32) -> Option<&'static VeinTierBand> {
    VEIN_TIER_WEIGHTS_BY_RING
        .iter()
        .find(|b| (b.first_ring..=b.last_ring).contains(&ring))
}

/// Draws a tier (1–5) from `band`'s weights: one `roll_int` per vein.
fn draw_vein_tier(band: &VeinTierBand, rng: &mut Rng) -> u8 {
    let total: u32 = band.weights.iter().sum();
    let mut roll = rng.roll_int(0, total - 1);
    for (i, &w) in band.weights.iter().enumerate() {
        if roll < w {
            return i as u8 + 1;
        }
        roll -= w;
    }
    unreachable!("roll_int(0, total - 1) is below the weights' sum")
}

const TERRAIN_CUM_ASHEN_PLAINS: f64     = 0.65;
const TERRAIN_CUM_SCORCHED_DESERT: f64  = 0.75;
const TERRAIN_CUM_RUINED_CITY: f64      = 0.83;
const TERRAIN_CUM_MAGMA_FLOW: f64       = 0.87;
const TERRAIN_CUM_COOLED_MAGMA: f64     = 0.91;
const TERRAIN_CUM_VOLCANIC_CALDERA: f64 = 0.93;
const TERRAIN_CUM_MOUNTAIN: f64         = 0.95;
const TERRAIN_CUM_RAVINE: f64           = 0.97;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HexTerrain {
    AshenPlains,
    ScorchedDesert,
    RuinedCity,
    CityState,
    GunOutpost,
    MagmaFlow,
    CooledMagma,
    VolcanicCaldera,
    Mountain,
    Ravine,
    ToxicZone,
}

impl HexTerrain {
    pub fn is_impassable(&self) -> bool {
        matches!(
            self,
            HexTerrain::MagmaFlow
                | HexTerrain::VolcanicCaldera
                | HexTerrain::Mountain
                | HexTerrain::Ravine
        )
    }

    pub fn travel_time_modifier(&self) -> f64 {
        match self {
            HexTerrain::AshenPlains | HexTerrain::ScorchedDesert | HexTerrain::ToxicZone => 1.0,
            HexTerrain::RuinedCity => 1.5,
            HexTerrain::CityState | HexTerrain::GunOutpost => 0.5,
            HexTerrain::CooledMagma => 2.0,
            // impassable — route validation must reject these before arrival time is computed
            HexTerrain::MagmaFlow
                | HexTerrain::VolcanicCaldera
                | HexTerrain::Mountain
                | HexTerrain::Ravine => f64::INFINITY,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MagmaVeinNode {
    pub q: i32,
    pub r: i32,
    pub tier: u8,
    pub is_tectonic_anchor: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SafeZoneLayout {
    pub centre: (i32, i32),
    pub hexes: Vec<(i32, i32)>,
    pub rim_hexes: Vec<(i32, i32)>,
}

#[derive(Debug, Clone)]
pub struct SectorMap {
    pub radius: u32,
    pub terrain: HashMap<String, HexTerrain>,
    pub magma_veins: Vec<MagmaVeinNode>,
    pub safe_zone: SafeZoneLayout,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpawnType {
    SoloQueue,
    CorporateCharter { charter_id: Uuid },
}

#[derive(Debug, Clone)]
pub struct PlayerSpawnRequest {
    pub wallet_address: Vec<u8>,
    pub spawn_type: SpawnType,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GatewayAssignment {
    pub wallet_address: Vec<u8>,
    pub q: i32,
    pub r: i32,
}

#[derive(Debug, Clone, PartialEq)]
enum Quadrant {
    NE,
    SE,
    SW,
    NW,
}

fn classify_quadrant(q: i32, r: i32) -> Quadrant {
    if q > 0 && r <= 0 {
        Quadrant::NE
    } else if q >= 0 && r > 0 {
        Quadrant::SE
    } else if q < 0 && r >= 0 {
        Quadrant::SW
    } else {
        Quadrant::NW
    }
}

fn next_quadrant_clockwise(q: Quadrant) -> Quadrant {
    match q {
        Quadrant::NE => Quadrant::SE,
        Quadrant::SE => Quadrant::SW,
        Quadrant::SW => Quadrant::NW,
        Quadrant::NW => Quadrant::NE,
    }
}

/// Assigns a gateway rim hex to each player. Solo players get a uniform random draw (the
/// shuffled rim order); past the rim's size, they round-robin over that same order.
/// The ≤1 per-hex spread holds for Solo players among themselves; Charter placement does
/// not consult Solo occupancy (GAP-73).
/// Charter groups are placed together in one quadrant with minimum 3-hex axial separation;
/// overflow spills clockwise to the next quadrant.
pub fn assign_gateway_hexes(
    safe_zone: &SafeZoneLayout,
    players: &[PlayerSpawnRequest],
    rng: &mut Rng,
) -> Vec<GatewayAssignment> {
    // rim_hexes is non-empty for any valid SafeZoneLayout with SAFE_ZONE_RADIUS = 5
    let rim = &safe_zone.rim_hexes;
    let mut results: Vec<GatewayAssignment> = Vec::new();

    let mut solo_players: Vec<&PlayerSpawnRequest> = Vec::new();
    let mut charter_groups: HashMap<Uuid, Vec<&PlayerSpawnRequest>> = HashMap::new();

    for player in players {
        match &player.spawn_type {
            SpawnType::SoloQueue => solo_players.push(player),
            SpawnType::CorporateCharter { charter_id } => {
                charter_groups.entry(*charter_id).or_default().push(player);
            }
        }
    }

    let mut rim_indices: Vec<usize> = (0..rim.len()).collect();
    for i in (1..rim.len()).rev() {
        let j = rng.roll_int(0, i as u32) as usize;
        rim_indices.swap(i, j);
    }
    for (slot, player) in solo_players.iter().enumerate() {
        let idx = rim_indices[slot % rim_indices.len()];
        results.push(GatewayAssignment {
            wallet_address: player.wallet_address.clone(),
            q: rim[idx].0,
            r: rim[idx].1,
        });
    }

    // TODO(phase-2): HashMap iteration order is deterministic within one process run
    // but varies across restarts. When Phase 2 runs multiple game servers, charter
    // members will receive different gateway hexes after a restart. Fix: replace this
    // HashMap with a BTreeMap keyed by charter_id, or collect and sort entries by
    // charter_id before iterating.
    for (charter_id, members) in &charter_groups {
        let q_idx = rng.roll_int(0, 3);
        let mut current_quadrant = match q_idx {
            0 => Quadrant::NE,
            1 => Quadrant::SE,
            2 => Quadrant::SW,
            _ => Quadrant::NW,
        };
        let mut quadrant_hexes: Vec<(i32, i32)> = rim
            .iter()
            .copied()
            .filter(|&(q, r)| classify_quadrant(q, r) == current_quadrant)
            .collect();
        let mut assigned: Vec<(i32, i32)> = Vec::new();

        for member in members {
            let valid: Vec<(i32, i32)> = quadrant_hexes
                .iter()
                .copied()
                .filter(|&(hq, hr)| {
                    !assigned.contains(&(hq, hr))
                        && assigned
                            .iter()
                            .all(|&(aq, ar)| hex_axial_distance(hq, hr, aq, ar) >= 3)
                })
                .collect();

            let chosen = if !valid.is_empty() {
                let idx = rng.roll_int(0, valid.len() as u32 - 1) as usize;
                valid[idx]
            } else {
                current_quadrant = next_quadrant_clockwise(current_quadrant);
                quadrant_hexes = rim
                    .iter()
                    .copied()
                    .filter(|&(q, r)| classify_quadrant(q, r) == current_quadrant)
                    .collect();
                tracing::warn!(
                    "Charter {:?} spilling to adjacent quadrant — insufficient valid \
                     hexes with 3-hex separation in starting quadrant",
                    charter_id
                );
                let valid2: Vec<(i32, i32)> = quadrant_hexes
                    .iter()
                    .copied()
                    .filter(|&(hq, hr)| {
                        !assigned.contains(&(hq, hr))
                            && assigned
                                .iter()
                                .all(|&(aq, ar)| hex_axial_distance(hq, hr, aq, ar) >= 3)
                    })
                    .collect();
                if !valid2.is_empty() {
                    let idx = rng.roll_int(0, valid2.len() as u32 - 1) as usize;
                    valid2[idx]
                } else {
                    *rim.iter()
                        .find(|&&hex| !assigned.contains(&hex))
                        .unwrap_or(&rim[0])
                }
            };

            assigned.push(chosen);
            results.push(GatewayAssignment {
                wallet_address: member.wallet_address.clone(),
                q: chosen.0,
                r: chosen.1,
            });
        }
    }

    results
}

/// Axial distance between two hex coordinates using cube coordinate formula.
pub fn hex_axial_distance(q1: i32, r1: i32, q2: i32, r2: i32) -> u32 {
    let dq = q1 - q2;
    let dr = r1 - r2;
    ((dq.abs() + (dq + dr).abs() + dr.abs()) / 2) as u32
}

/// Convert polar coordinates to the nearest valid axial hex coordinate.
/// Uses cube-coordinate rounding to snap to the hex grid.
fn polar_to_axial(angle_rad: f64, radius: f64) -> (i32, i32) {
    let fx = radius * angle_rad.cos();
    let fz = radius * angle_rad.sin();
    let fy = -fx - fz;
    let rx = fx.round() as i32;
    let ry = fy.round() as i32;
    let rz = fz.round() as i32;
    let dx = (rx as f64 - fx).abs();
    let dy = (ry as f64 - fy).abs();
    let dz = (rz as f64 - fz).abs();
    if dx > dy && dx > dz {
        (-ry - rz, rz)
    } else if dy > dz {
        (rx, rz)
    } else {
        (rx, -rx - ry)
    }
}

fn terrain_passable_for_vein(
    q: i32,
    r: i32,
    terrain: &HashMap<String, HexTerrain>,
) -> bool {
    let key = format!("{},{}", q, r);
    !terrain.get(&key).map(|t| t.is_impassable()).unwrap_or(true)
}

/// Axial steps to the six neighbours of a hex, in ring-walk order.
const HEX_DIRECTIONS: [(i32, i32); 6] = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1), (0, 1)];

fn hexes_adjacent(a: (i32, i32), b: (i32, i32)) -> bool {
    hex_axial_distance(a.0, a.1, b.0, b.1) == 1
}

/// The `index`-th hex (0 ≤ index < 6·ring) of the ring at axial distance `ring` from the
/// centre, walking the ring in one direction from (−ring, ring). Every hex it returns is
/// exactly on `ring`, and consecutive indices are adjacent, so an index range is an arc.
fn ring_hex(ring: u32, index: u32) -> (i32, i32) {
    let side_len = ring as i32;
    let (mut q, mut r) = (-side_len, side_len);
    let mut remaining = index as i32;
    for &(dq, dr) in &HEX_DIRECTIONS {
        let steps = remaining.min(side_len);
        q += dq * steps;
        r += dr * steps;
        remaining -= steps;
    }
    (q, r)
}

/// Picks one Forward Outpost hex and its Tectonic Anchor for angular sector `sector` of
/// `sectors`, on ring `ring`. The sector is the arc `[sector·6r/sectors, (sector+1)·6r/sectors)`
/// of that ring; `offset` (in [0, 1)) picks the starting hex in the arc, and the search walks
/// outward from it along the arc, never leaving the arc or the ring.
///
/// An Outpost hex is passable, holds no vein and no Outpost, and touches no existing Anchor.
/// Its Anchor is the first neighbour (in `HEX_DIRECTIONS` order) that is on the Outpost rings
/// (`FORWARD_OUTPOST_MIN_RADIUS..=FORWARD_OUTPOST_MAX_RADIUS`, canon Anchor rings too), passable,
/// free of veins and Outposts, and touches no other Outpost. So every Outpost ends with exactly
/// one adjacent Anchor.
fn place_outpost(
    sector: u32,
    sectors: u32,
    offset: f64,
    ring: u32,
    terrain: &HashMap<String, HexTerrain>,
    dynamic_sites: &[(i32, i32)],
    anchors: &[(i32, i32)],
    outposts: &[(i32, i32)],
) -> Option<((i32, i32), (i32, i32))> {
    let ring_len = 6 * ring;
    let arc_start = sector * ring_len / sectors;
    let arc_len = (sector + 1) * ring_len / sectors - arc_start;
    let first = ((offset * arc_len as f64) as u32).min(arc_len - 1) as i64;

    let has_vein = |h: (i32, i32)| dynamic_sites.contains(&h) || anchors.contains(&h);
    let touches_anchor = |h: (i32, i32)| anchors.iter().any(|&a| hexes_adjacent(a, h));
    let anchor_rings = FORWARD_OUTPOST_MIN_RADIUS..=FORWARD_OUTPOST_MAX_RADIUS;

    for step in 0..arc_len as i64 {
        for rel in [first + step, first - step].into_iter().take(if step == 0 { 1 } else { 2 }) {
            if rel < 0 || rel >= arc_len as i64 {
                continue;
            }
            let outpost = ring_hex(ring, arc_start + rel as u32);
            if !terrain_passable_for_vein(outpost.0, outpost.1, terrain)
                || has_vein(outpost)
                || outposts.contains(&outpost)
                || touches_anchor(outpost)
            {
                continue;
            }
            let anchor = HEX_DIRECTIONS.iter().map(|&(dq, dr)| (outpost.0 + dq, outpost.1 + dr)).find(|&n| {
                anchor_rings.contains(&hex_axial_distance(n.0, n.1, 0, 0))
                    && terrain_passable_for_vein(n.0, n.1, terrain)
                    && !has_vein(n)
                    && !outposts.contains(&n)
                    && !outposts.iter().any(|&o| hexes_adjacent(o, n))
            });
            if let Some(anchor) = anchor {
                return Some((outpost, anchor));
            }
        }
    }
    None
}

pub fn generate_sector_map(seed: u32, radius: u32) -> SectorMap {
    let mut rng = Rng::new(seed);
    let mut terrain: HashMap<String, HexTerrain> = HashMap::new();
    let mut safe_zone_hexes: Vec<(i32, i32)> = Vec::new();
    let mut safe_zone_rim: Vec<(i32, i32)> = Vec::new();

    // Phase A: terrain fill
    for q in -(radius as i32)..=(radius as i32) {
        let r_min = (-(radius as i32)).max(-q - radius as i32);
        let r_max = (radius as i32).min(-q + radius as i32);
        for r in r_min..=r_max {
            let dist = hex_axial_distance(q, r, 0, 0);
            let hex_terrain = if dist == radius {
                HexTerrain::Mountain
            } else if dist <= SAFE_ZONE_RADIUS {
                HexTerrain::CityState
            } else {
                let roll = rng.next_f64();
                if roll < TERRAIN_CUM_ASHEN_PLAINS {
                    HexTerrain::AshenPlains
                } else if roll < TERRAIN_CUM_SCORCHED_DESERT {
                    HexTerrain::ScorchedDesert
                } else if roll < TERRAIN_CUM_RUINED_CITY {
                    HexTerrain::RuinedCity
                } else if roll < TERRAIN_CUM_MAGMA_FLOW {
                    HexTerrain::MagmaFlow
                } else if roll < TERRAIN_CUM_COOLED_MAGMA {
                    HexTerrain::CooledMagma
                } else if roll < TERRAIN_CUM_VOLCANIC_CALDERA {
                    HexTerrain::VolcanicCaldera
                } else if roll < TERRAIN_CUM_MOUNTAIN {
                    HexTerrain::Mountain
                } else if roll < TERRAIN_CUM_RAVINE {
                    HexTerrain::Ravine
                } else {
                    HexTerrain::ToxicZone
                }
            };
            if dist <= SAFE_ZONE_RADIUS {
                safe_zone_hexes.push((q, r));
                if dist == SAFE_ZONE_RADIUS {
                    safe_zone_rim.push((q, r));
                }
            }
            terrain.insert(format!("{},{}", q, r), hex_terrain);
        }
    }

    let safe_zone = SafeZoneLayout {
        centre: (0, 0),
        hexes: safe_zone_hexes,
        rim_hexes: safe_zone_rim,
    };

    // Phase B: Dynamic Vein sites. Three placement passes, each rolling a count and then a
    // distance per vein. They set density only (ODQ-78), not tier: tiers are drawn in
    // Phase D, after every position is fixed, so the ore mix moves no vein and no outpost.
    let mut dynamic_sites: Vec<(i32, i32)> = Vec::new();
    let pass3_max = radius.saturating_sub(2);
    for (count_min, count_max, dist_min, dist_max) in
        [(20, 30, 6, 12), (15, 25, 13, 20), (10, 20, 21, pass3_max)]
    {
        let count = rng.roll_int(count_min, count_max);
        for _ in 0..count {
            let angle = rng.next_f64() * 2.0 * PI;
            let dist = rng.roll_int(dist_min, dist_max);
            let (q, r) = polar_to_axial(angle, dist as f64);
            if !terrain_passable_for_vein(q, r, &terrain)
                || hex_axial_distance(q, r, 0, 0) <= SAFE_ZONE_RADIUS
                || dynamic_sites.contains(&(q, r))
            {
                continue;
            }
            dynamic_sites.push((q, r));
        }
    }

    // Phase C: forward outpost placement. Each Outpost sits on its rolled ring (15–20), in
    // its own angular sector, with exactly one Tectonic Anchor beside it, also on rings
    // 15–20 (World_Map_Design: Outposts at distance 15–20; Magma_Vein: Anchors at 15–20,
    // one per angular sector). `ring_hex` keeps the ring exactly; `polar_to_axial` does not
    // (it lands a rolled radius r anywhere on rings ~0.71r–1.41r), so it is not used here.
    // The RNG draws are the same as before: the count, then per Outpost one offset and one ring.
    let outpost_count = rng.roll_int(FORWARD_OUTPOST_COUNT_MIN, FORWARD_OUTPOST_COUNT_MAX);
    let mut outposts: Vec<(i32, i32)> = Vec::new();
    let mut anchor_sites: Vec<(i32, i32)> = Vec::new();

    for i in 0..outpost_count {
        let offset = rng.next_f64();
        let ring = rng.roll_int(FORWARD_OUTPOST_MIN_RADIUS, FORWARD_OUTPOST_MAX_RADIUS);
        let Some((outpost, anchor)) = place_outpost(
            i, outpost_count, offset, ring, &terrain, &dynamic_sites, &anchor_sites, &outposts,
        ) else {
            // Not reached at the canon radius: a sector holds at least 18 hexes of its ring.
            tracing::warn!(
                sector = i,
                ring,
                "Forward Outpost: no hex in its sector of its ring has a valid Tectonic Anchor slot"
            );
            continue;
        };
        terrain.insert(format!("{},{}", outpost.0, outpost.1), HexTerrain::GunOutpost);
        outposts.push(outpost);
        anchor_sites.push(anchor);
    }

    // Phase D: the ore mix. Each Dynamic Vein, in placement order, draws its tier from its
    // ring's band. At the canon radius every site has a band: Phase B refuses rings 0–5,
    // and the edge ring is Mountain. A site in no band (a larger test radius only) has no
    // ore under the ruling, so it gets no vein.
    let mut magma_veins: Vec<MagmaVeinNode> =
        Vec::with_capacity(dynamic_sites.len() + anchor_sites.len());
    for (q, r) in dynamic_sites {
        let Some(band) = vein_tier_band(hex_axial_distance(q, r, 0, 0)) else { continue };
        let tier = draw_vein_tier(band, &mut rng);
        magma_veins.push(MagmaVeinNode { q, r, tier, is_tectonic_anchor: false });
    }
    // Anchor Veins sit outside the table: always tier 3.
    for (q, r) in anchor_sites {
        magma_veins.push(MagmaVeinNode { q, r, tier: TECTONIC_ANCHOR_TIER, is_tectonic_anchor: true });
    }

    SectorMap { radius, terrain, magma_veins, safe_zone }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn test_safe_zone() -> SafeZoneLayout {
        generate_sector_map(42, MAP_RADIUS_HEXES).safe_zone
    }

    #[test]
    fn test_determinism() {
        let map1 = generate_sector_map(12345, MAP_RADIUS_HEXES);
        let map2 = generate_sector_map(12345, MAP_RADIUS_HEXES);
        assert_eq!(map1.terrain.len(), map2.terrain.len());
        for (k, v) in &map1.terrain {
            assert_eq!(
                map2.terrain.get(k),
                Some(v),
                "terrain mismatch at {}",
                k
            );
        }
        assert_eq!(map1.magma_veins.len(), map2.magma_veins.len());
        for (i, (v1, v2)) in map1.magma_veins.iter().zip(map2.magma_veins.iter()).enumerate() {
            assert_eq!(v1, v2, "vein {} differs", i);
        }
        assert_eq!(map1.safe_zone.centre,    map2.safe_zone.centre);
        assert_eq!(map1.safe_zone.hexes,     map2.safe_zone.hexes);
        assert_eq!(map1.safe_zone.rim_hexes, map2.safe_zone.rim_hexes);
    }

    #[test]
    fn test_safe_zone_is_city_state() {
        let map = generate_sector_map(12345, MAP_RADIUS_HEXES);
        for &(q, r) in &map.safe_zone.hexes {
            let key = format!("{},{}", q, r);
            assert_eq!(
                map.terrain.get(&key),
                Some(&HexTerrain::CityState),
                "safe zone hex ({},{}) is not CityState",
                q, r
            );
        }
    }

    #[test]
    fn test_rim_hexes_at_distance_5() {
        let map = generate_sector_map(12345, MAP_RADIUS_HEXES);
        for &(q, r) in &map.safe_zone.rim_hexes {
            assert_eq!(
                hex_axial_distance(q, r, 0, 0),
                SAFE_ZONE_RADIUS,
                "rim hex ({},{}) is not at distance {}",
                q, r, SAFE_ZONE_RADIUS
            );
        }
    }

    // Canon literals (Director ruling 2026-12-08, World_Map_Design § Ore floors), written out
    // here rather than read from VEIN_TIER_WEIGHTS_BY_RING, so a wrong table fails these tests.
    const CANON_BANDS: [(u32, u32, [u32; 5]); 6] = [
        (6, 14, [65, 35, 0, 0, 0]),
        (15, 18, [30, 20, 50, 0, 0]),
        (19, 22, [20, 15, 65, 0, 0]),
        (23, 25, [15, 10, 35, 40, 0]),
        (26, 29, [10, 10, 25, 25, 30]),
        (30, 34, [8, 7, 20, 20, 45]),
    ];

    fn canon_band_index(ring: u32) -> usize {
        CANON_BANDS
            .iter()
            .position(|&(lo, hi, _)| (lo..=hi).contains(&ring))
            .unwrap_or_else(|| panic!("ring {ring} is in no canon band"))
    }

    fn ring_of(v: &MagmaVeinNode) -> u32 {
        hex_axial_distance(v.q, v.r, 0, 0)
    }

    #[test]
    fn vein_tiers_respect_the_ore_floors() {
        let mut checked = 0usize;
        for seed in 0u32..50 {
            let map = generate_sector_map(seed, MAP_RADIUS_HEXES);
            for v in &map.magma_veins {
                let ring = ring_of(v);
                assert!(ring >= 6, "seed {seed}: vein at ({},{}) is inside ring 6 (ring {ring})", v.q, v.r);
                assert!(ring <= 34, "seed {seed}: vein at ({},{}) is on ring {ring}", v.q, v.r);
                assert!((1..=5).contains(&v.tier), "seed {seed}: vein tier {} out of range", v.tier);
                let floor = match v.tier {
                    1 | 2 => 6,
                    3 => 15,
                    4 => 23,
                    _ => 26,
                };
                assert!(
                    ring >= floor,
                    "seed {seed}: T{} vein at ({},{}) sits on ring {ring}, inside its floor {floor}",
                    v.tier, v.q, v.r
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "no veins generated");
    }

    #[test]
    fn every_tectonic_anchor_vein_is_tier_3() {
        let mut anchors = 0usize;
        for seed in 0u32..50 {
            let map = generate_sector_map(seed, MAP_RADIUS_HEXES);
            for v in map.magma_veins.iter().filter(|v| v.is_tectonic_anchor) {
                assert_eq!(v.tier, 3, "seed {seed}: anchor at ({},{}) is T{}", v.q, v.r, v.tier);
                anchors += 1;
            }
        }
        assert!(anchors > 0, "no anchors placed across 50 seeds");
    }

    #[test]
    fn low_tier_veins_appear_in_every_band() {
        // A floor is not a wall: T1 and T2 keep turning up out to the 30–34 band.
        let mut seen = [[false; 2]; 6];
        for seed in 0u32..50 {
            let map = generate_sector_map(seed, MAP_RADIUS_HEXES);
            for v in map.magma_veins.iter().filter(|v| !v.is_tectonic_anchor && v.tier <= 2) {
                seen[canon_band_index(ring_of(v))][v.tier as usize - 1] = true;
            }
        }
        for (i, &(lo, hi, _)) in CANON_BANDS.iter().enumerate() {
            assert!(seen[i][0], "no T1 vein in rings {lo}–{hi} across 50 seeds");
            assert!(seen[i][1], "no T2 vein in rings {lo}–{hi} across 50 seeds");
        }
    }

    #[test]
    fn vein_tier_shares_match_the_ore_mix() {
        let mut counts = [[0u32; 5]; 6];
        for seed in 0u32..200 {
            let map = generate_sector_map(seed, MAP_RADIUS_HEXES);
            for v in map.magma_veins.iter().filter(|v| !v.is_tectonic_anchor) {
                counts[canon_band_index(ring_of(v))][v.tier as usize - 1] += 1;
            }
        }
        for (i, &(lo, hi, weights)) in CANON_BANDS.iter().enumerate() {
            let total: u32 = counts[i].iter().sum();
            assert!(total > 0, "no veins in rings {lo}–{hi} across 200 seeds");
            for t in 0..5 {
                let observed = 100.0 * counts[i][t] as f64 / total as f64;
                let expected = weights[t] as f64;
                assert!(
                    (observed - expected).abs() <= 5.0,
                    "rings {lo}–{hi}: T{} share {observed:.1}% vs canon {expected}% (n = {total}, counts {:?})",
                    t + 1, counts[i]
                );
            }
        }
    }

    #[test]
    fn test_no_vein_on_impassable_terrain() {
        let map = generate_sector_map(12345, MAP_RADIUS_HEXES);
        for vein in &map.magma_veins {
            let key = format!("{},{}", vein.q, vein.r);
            let terrain = map.terrain.get(&key).expect("vein at hex with no terrain entry");
            assert!(
                !terrain.is_impassable(),
                "vein at ({},{}) is on impassable terrain {:?}",
                vein.q, vein.r, terrain
            );
        }
    }

    #[test]
    fn outposts_and_anchors_sit_on_rings_15_to_20_in_pairs() {
        // Canon literals (World_Map_Design: Outposts at distance 15–20, each next to an
        // Anchor; Magma_Vein: Anchors at 15–20), not read from the FORWARD_OUTPOST_* consts.
        let rings = 15..=20u32;
        let mut outpost_total = 0usize;
        for seed in 0u32..50 {
            let map = generate_sector_map(seed, MAP_RADIUS_HEXES);
            let outposts: Vec<(i32, i32)> = map
                .terrain
                .iter()
                .filter(|(_, t)| **t == HexTerrain::GunOutpost)
                .map(|(k, _)| {
                    let p: Vec<i32> = k.split(',').map(|s| s.parse().unwrap()).collect();
                    (p[0], p[1])
                })
                .collect();
            let anchors: Vec<(i32, i32)> = map
                .magma_veins
                .iter()
                .filter(|v| v.is_tectonic_anchor)
                .map(|v| (v.q, v.r))
                .collect();
            assert!(
                (3..=5).contains(&outposts.len()),
                "seed {seed}: {} Outposts, canon is 3–5",
                outposts.len()
            );
            assert_eq!(anchors.len(), outposts.len(), "seed {seed}: one Anchor per Outpost");
            for &(q, r) in &outposts {
                let ring = hex_axial_distance(q, r, 0, 0);
                assert!(rings.contains(&ring), "seed {seed}: Outpost at ({q},{r}) is on ring {ring}");
                let adjacent = anchors
                    .iter()
                    .filter(|&&(aq, ar)| hex_axial_distance(q, r, aq, ar) == 1)
                    .count();
                assert_eq!(adjacent, 1, "seed {seed}: Outpost at ({q},{r}) has {adjacent} adjacent Anchors");
            }
            for &(q, r) in &anchors {
                let ring = hex_axial_distance(q, r, 0, 0);
                assert!(rings.contains(&ring), "seed {seed}: Anchor at ({q},{r}) is on ring {ring}");
            }
            outpost_total += outposts.len();
        }
        assert!(outpost_total >= 150, "fewer than 3 Outposts per map over 50 seeds");
    }

    #[test]
    fn test_gun_outpost_count_in_range() {
        let map = generate_sector_map(12345, MAP_RADIUS_HEXES);
        let count = map
            .terrain
            .values()
            .filter(|t| **t == HexTerrain::GunOutpost)
            .count() as u32;
        assert!(
            count >= FORWARD_OUTPOST_COUNT_MIN && count <= FORWARD_OUTPOST_COUNT_MAX,
            "GunOutpost count {} not in [{}, {}]",
            count, FORWARD_OUTPOST_COUNT_MIN, FORWARD_OUTPOST_COUNT_MAX
        );
    }

    #[test]
    fn test_every_gun_outpost_adjacent_to_tectonic_anchor() {
        let map = generate_sector_map(12345, MAP_RADIUS_HEXES);
        let anchor_coords: Vec<(i32, i32)> = map
            .magma_veins
            .iter()
            .filter(|v| v.is_tectonic_anchor)
            .map(|v| (v.q, v.r))
            .collect();

        for (key, terrain) in &map.terrain {
            if *terrain != HexTerrain::GunOutpost {
                continue;
            }
            let parts: Vec<i32> = key.split(',').map(|s| s.parse().unwrap()).collect();
            let (q, r) = (parts[0], parts[1]);
            let neighbours = [
                (q + 1, r), (q - 1, r),
                (q, r + 1), (q, r - 1),
                (q + 1, r - 1), (q - 1, r + 1),
            ];
            let has_anchor = neighbours.iter().any(|pos| anchor_coords.contains(pos));
            assert!(
                has_anchor,
                "GunOutpost at ({},{}) has no adjacent tectonic anchor",
                q, r
            );
        }
    }

    #[test]
    fn test_no_gun_outpost_on_impassable_terrain() {
        assert!(
            !HexTerrain::GunOutpost.is_impassable(),
            "GunOutpost.is_impassable() must return false"
        );
        let map = generate_sector_map(12345, MAP_RADIUS_HEXES);
        for (key, terrain) in &map.terrain {
            if *terrain == HexTerrain::GunOutpost {
                assert!(
                    !terrain.is_impassable(),
                    "GunOutpost at {} is marked impassable",
                    key
                );
            }
        }
    }

    #[test]
    fn test_solo_queue_lands_on_rim_hex() {
        let safe_zone = test_safe_zone();
        let players = vec![PlayerSpawnRequest {
            wallet_address: vec![1, 2, 3],
            spawn_type: SpawnType::SoloQueue,
        }];
        let mut rng = sim_engine::rng::Rng::new(42);
        let assignments = assign_gateway_hexes(&safe_zone, &players, &mut rng);
        assert_eq!(assignments.len(), 1);
        let a = &assignments[0];
        assert!(
            safe_zone.rim_hexes.contains(&(a.q, a.r)),
            "assignment ({},{}) not in rim_hexes",
            a.q, a.r
        );
    }

    #[test]
    fn test_charter_members_in_same_quadrant() {
        let safe_zone = test_safe_zone();
        let charter_id = Uuid::nil();
        let players = vec![
            PlayerSpawnRequest { wallet_address: vec![1], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![2], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![3], spawn_type: SpawnType::CorporateCharter { charter_id } },
        ];
        let mut rng = sim_engine::rng::Rng::new(42);
        let assignments = assign_gateway_hexes(&safe_zone, &players, &mut rng);
        assert_eq!(assignments.len(), 3);
        let first_quadrant = super::classify_quadrant(assignments[0].q, assignments[0].r);
        for a in &assignments {
            assert_eq!(
                super::classify_quadrant(a.q, a.r),
                first_quadrant,
                "assignment ({},{}) is in a different quadrant",
                a.q, a.r
            );
        }
    }

    #[test]
    fn test_charter_pairs_have_min_3_hex_separation() {
        let safe_zone = test_safe_zone();
        let charter_id = Uuid::nil();
        let players = vec![
            PlayerSpawnRequest { wallet_address: vec![1], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![2], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![3], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![4], spawn_type: SpawnType::CorporateCharter { charter_id } },
        ];
        let mut rng = sim_engine::rng::Rng::new(42);
        let assignments = assign_gateway_hexes(&safe_zone, &players, &mut rng);
        assert_eq!(assignments.len(), 4);
        for i in 0..assignments.len() {
            for j in (i + 1)..assignments.len() {
                let a = &assignments[i];
                let b = &assignments[j];
                let dist = hex_axial_distance(a.q, a.r, b.q, b.r);
                assert!(
                    dist >= 3,
                    "pair ({},{}) and ({},{}) have separation {} < 3",
                    a.q, a.r, b.q, b.r, dist
                );
            }
        }
    }

    #[test]
    fn test_five_member_charter_fully_placed() {
        let safe_zone = test_safe_zone();
        let charter_id = Uuid::nil();
        let players: Vec<PlayerSpawnRequest> = (1u8..=5)
            .map(|i| PlayerSpawnRequest {
                wallet_address: vec![i],
                spawn_type: SpawnType::CorporateCharter { charter_id },
            })
            .collect();
        let mut rng = sim_engine::rng::Rng::new(42);
        let assignments = assign_gateway_hexes(&safe_zone, &players, &mut rng);
        assert_eq!(assignments.len(), 5, "expected 5 assignments");
        for a in &assignments {
            assert!(
                safe_zone.rim_hexes.contains(&(a.q, a.r)),
                "assignment ({},{}) not in rim_hexes",
                a.q, a.r
            );
        }
    }

    #[test]
    fn gateway_overflow_round_robins_over_the_rim() {
        let safe_zone = test_safe_zone();
        // Canon (GAP-70): 30 rim hexes at axial distance 5. Nothing below derives from len().
        assert_eq!(safe_zone.rim_hexes.len(), 30);
        let solo = |n: u8| -> Vec<PlayerSpawnRequest> {
            (0..n).map(|i| PlayerSpawnRequest { wallet_address: vec![i], spawn_type: SpawnType::SoloQueue }).collect()
        };

        let big = assign_gateway_hexes(&safe_zone, &solo(65), &mut sim_engine::rng::Rng::new(42));
        assert_eq!(big.len(), 65);
        let mut counts: HashMap<(i32, i32), usize> = HashMap::new();
        for a in &big {
            *counts.entry((a.q, a.r)).or_default() += 1;
        }
        assert_eq!(counts.len(), 30, "every rim hex is used");
        for (hex, n) in &counts {
            assert!(*n == 2 || *n == 3, "hex {hex:?} holds {n}, expected 2 or 3");
        }
        assert_eq!(counts.values().filter(|n| **n == 3).count(), 5, "65 = 2*30 + 5");

        let small = assign_gateway_hexes(&safe_zone, &solo(30), &mut sim_engine::rng::Rng::new(42));
        assert_eq!(small.len(), 30);
        for (s, b) in small.iter().zip(big.iter()) {
            assert_eq!(s.wallet_address, b.wallet_address);
            assert_eq!((s.q, s.r), (b.q, b.r), "unchanged at <=30 players");
        }
    }

    #[test]
    fn test_assign_gateway_hexes_is_deterministic() {
        let safe_zone = test_safe_zone();
        let charter_id = Uuid::nil();
        let players = vec![
            PlayerSpawnRequest { wallet_address: vec![1], spawn_type: SpawnType::SoloQueue },
            PlayerSpawnRequest { wallet_address: vec![2], spawn_type: SpawnType::SoloQueue },
            PlayerSpawnRequest { wallet_address: vec![3], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![4], spawn_type: SpawnType::CorporateCharter { charter_id } },
            PlayerSpawnRequest { wallet_address: vec![5], spawn_type: SpawnType::CorporateCharter { charter_id } },
        ];
        let mut rng1 = sim_engine::rng::Rng::new(42);
        let result1 = assign_gateway_hexes(&safe_zone, &players, &mut rng1);
        let mut rng2 = sim_engine::rng::Rng::new(42);
        let result2 = assign_gateway_hexes(&safe_zone, &players, &mut rng2);
        assert_eq!(result1, result2);
    }
}
