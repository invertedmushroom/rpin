# Verified documentation authoring

## Checking a claim

| Claim | Where to check |
|---|---|
| Shell command / script | Execute it, or confirm the script exists in the owning manifest (`package.json` scripts, `pyproject.toml`, task runner config) |
| CLI flag | Check the installed tool's help output or source |
| File or directory path | Confirm the path exists in the live tree at cite time |
| Environment variable | Confirm it appears in the committed env example file or the config module that reads it |
| Behavioral guarantee | Name the test that asserts the specific outcome. Qualify or omit any guarantee the test does not cover. |
| Count ("N tests pass") | Produce the count by running the suite in this session, or cite the command instead of the number |
| Version number | Read the declared version from the manifest or the resolved version from the lockfile, as appropriate |

Use repository-relative paths and placeholder credentials in examples. Where
a script already defines a check, name the script so the instructions stay
accurate as its inputs change.
