"""Prints what the original gives for the values in hidden.rs."""
import sys
sys.path.insert(0, "start/legacy")
from payroll import *
print([week_index(*a) for a in [(20, 6), (6, 6), (5, 6), (-1, 6), (-2, 5)]])
print([average(h) for h in [[8, 7], [1, 2, 2, 2], [1, 0, 0, 0], [3, 0, 0, 0], [-1, 0, 0, 0], [5, 0, 0, 0, 0, 0, 0, 0], [15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], []]])
print([initials(n) for n in ["ada  lovelace", " émile zola", "ßeta x", ""]])
print([mask(a) for a in ["12345678", "123", "", "ÄÖ345678"]])
print(chunks("ABCDEFG", 3), chunks("žluť", 2), chunks("", 2))
print(by_department([("ops", "a"), ("dev", "b"), ("ops", "c"), ("art", "d")]))
print(ranking([("a", 1), ("b", 3), ("c", 3), ("d", 2), ("e", 3)]))
print([share(*a) for a in [(1, 3), (1, 1), (1, 16), (5, 0), (-1, 8), (1, 2000), (3, 2000), (25, 2)]])
print([yes(t) for t in [" YES\n", "True", "1", "yep", ""]])
