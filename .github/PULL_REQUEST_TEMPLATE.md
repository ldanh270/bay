## Summary

<!-- Describe what this pull request changes and why. -->

## Related Issues

<!-- Link related issues, e.g. Closes #123 -->

## Type of Change

- [ ] Bug fix (non-breaking change fixing an issue)
- [ ] New feature (non-breaking change adding functionality)
- [ ] Breaking change (fix or feature causing existing behavior to change)
- [ ] Documentation / community standards update
- [ ] Refactor / internal cleanup

## Verification

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo test --workspace --locked` passes on Windows / Linux
- [ ] `cargo test --manifest-path desktop/Cargo.toml --locked` and `clippy` pass (if Desktop changed)
- [ ] Relevant compatibility tests under `tests/compat/` pass (if engine/runtime/builder/compose changed)

## Checklist

- [ ] My code follows the project's style and architecture conventions
- [ ] I have added or updated tests covering my changes
- [ ] I have updated documentation where needed
