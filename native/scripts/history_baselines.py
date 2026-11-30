"""Select the comparison scope for each chronological CastleMiner build."""
from datetime import datetime


def comparison_pairs(catalog):
    chronological = sorted(catalog, key=lambda build: (
        datetime.fromisoformat(build["timestamp"]), build["manifest_id"]))
    previous_build = previous_stable = None
    for current in chronological:
        beta = current["branch"] == "beta"
        yield (previous_build if beta else previous_stable), current
        previous_build = current
        if not beta:
            previous_stable = current
