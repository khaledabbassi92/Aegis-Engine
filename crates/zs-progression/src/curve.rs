use zs_core::GameplayConfig;

#[derive(Debug, Clone)]
pub struct XpCurve {
    pub base: f64,
    pub exponent: f64,
    pub linear_step: f64,
    pub max_level: u32,
}

impl XpCurve {
    pub fn from_config(cfg: &GameplayConfig) -> Self {
        Self {
            base: cfg.xp_base.max(10.0),
            exponent: cfg.xp_exponent.max(1.0),
            linear_step: cfg.xp_linear_step.max(0.0),
            max_level: 100,
        }
    }

    /// Cumulative total XP required to reach `level` (Level 1 = 0 XP).
    pub fn total_xp_for_level(&self, level: u32) -> u64 {
        if level <= 1 {
            return 0;
        }
        let n = (level - 1) as f64;
        let raw = self.base * n.powf(self.exponent) + self.linear_step * n;
        raw.round().max(0.0) as u64
    }

    /// Computes current level (1..=max_level) from total XP.
    pub fn level_for_total_xp(&self, total_xp: u64) -> u32 {
        let mut lvl = 1;
        while lvl < self.max_level && total_xp >= self.total_xp_for_level(lvl + 1) {
            lvl += 1;
        }
        lvl
    }

    /// Progress fraction [0.0, 1.0] within current level.
    pub fn level_progress(&self, total_xp: u64) -> (u32, u64, u64) {
        let level = self.level_for_total_xp(total_xp);
        let current_floor = self.total_xp_for_level(level);
        if level >= self.max_level {
            return (level, 0, 0);
        }
        let next_floor = self.total_xp_for_level(level + 1);
        (
            level,
            total_xp.saturating_sub(current_floor),
            next_floor.saturating_sub(current_floor),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xp_curve_is_monotonic() {
        let curve = XpCurve::from_config(&GameplayConfig::default());
        assert_eq!(curve.total_xp_for_level(1), 0);
        let mut prev = 0;
        for lvl in 2..=50 {
            let xp = curve.total_xp_for_level(lvl);
            assert!(xp > prev, "level {lvl} xp {xp} must exceed {prev}");
            assert_eq!(curve.level_for_total_xp(xp), lvl);
            prev = xp;
        }
    }

    mod prop_tests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn xp_curve_monotonic_and_consistent(xp in 0u64..5_000_000u64) {
                let curve = XpCurve::from_config(&GameplayConfig::default());
                let (lvl, into_lvl, needed) = curve.level_progress(xp);
                prop_assert!(lvl >= 1 && lvl <= curve.max_level);
                if lvl < curve.max_level {
                    prop_assert!(into_lvl < needed || needed == 0);
                    prop_assert!(xp >= curve.total_xp_for_level(lvl));
                    prop_assert!(xp < curve.total_xp_for_level(lvl + 1));
                }
            }
        }
    }
}
