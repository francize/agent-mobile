/// Raised together with `RUNNER_VERSION` of the host and `CURRENT_PROJECT_VERSION` of the project whenever the host
/// needs something that an older Runner cannot do. `ios_runner_project_contract.rs` holds the three together.
enum RunnerVersion {
    static let number = 3
}
