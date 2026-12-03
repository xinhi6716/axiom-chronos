use super::{
    suite_plan, Duration, Path, Res, FULLTEST_ATTEMPTS, PLATFORMS, TOOLCHAIN_TIMEOUT,
    VALIDATION_COMMAND_TIMEOUT,
};

/// Command time for the longest release plan, including its infrastructure retry.
/// The bridge manifest gives 59 minutes of headroom over the current 2 × (30 s + 19 × 1800 s).
#[doc(hidden)]
pub fn fulltest_command_budget(repo: &Path) -> Res<Duration> {
    let mut longest = Duration::ZERO;
    for platform in PLATFORMS {
        let (plan, _) = suite_plan(repo, platform, true)?;
        let attempt = TOOLCHAIN_TIMEOUT + VALIDATION_COMMAND_TIMEOUT * plan.len() as u32;
        longest = longest.max(attempt * FULLTEST_ATTEMPTS);
    }
    Ok(longest)
}
