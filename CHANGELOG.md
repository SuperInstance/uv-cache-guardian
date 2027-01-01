# Changelog

## 0.2.0

- Bandwidth and time were never measured but shown as within budget. They are now "not measured", and `--max-bandwidth` and `--max-time-secs` are refused.
- A missing or unreadable cache folder is an error, not 0 bytes.
- `check` exits with an error when over the disk budget.
- `status --output` works, also when given after the command.
- `uv.lock` and requirements files are read as package names (new: `parse_packages`). Unreadable project files are errors.
- `select_evictions` no longer lists packages that another project uses. `evict --target` is refused: sizes are not measured.
- `analyze` no longer drops the first row of a history without a header, and rejects bad numbers.
- Savings estimates based on assumed sizes are no longer printed or serialised.
- Negative, NaN and oversize sizes are rejected; a snapshot that would not load again is an error.
- Very large counts and time windows no longer panic; a `uv.lock` package whose registry address contains "virtual" or "editable" is no longer left out.
- The README examples compile.
- Licence: MIT.
- One older test expected a missing project file to be skipped; it now expects an error.
- Removed the README's cost table: it was not measured.
