# Generated formal unit ACCEPT (GD-04 / SK-46)

The unit runs the skill's project-local check and the validator, joined with `&&`.
For the validator, set `AXIOM_FORMAL_PROJECT` to the target checkout and
`AXIOM_FORMAL_AREA` to the area after `verify-formal-`. From the Chronos checkout run:

```sh
cargo test --locked --offline --test formal_verify -- --ignored --exact generated_unit_skill_accept
```

`generated_unit_accept_propagates_validator_failure` exercises that entry point on a
valid temp project and on one with an unrelated build diagnostic. The playbook-router
owns writing these commands into the target unit's ACCEPT.
