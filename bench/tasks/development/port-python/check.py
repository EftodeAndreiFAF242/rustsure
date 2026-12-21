"""Prints what the original gives for the values in hidden.rs."""
import sys
sys.path.insert(0, "start/legacy")
from invoice import *
print([split_minutes(*a) for a in [(125, 60), (-7, 15), (-30, 15), (7, -15)]])
print([vat(*a) for a in [(100.0, 19.0), (2.5, 5.0), (13.375, 20.0), (12.5, 1.0), (37.5, 1.0)]])
print([short_ref(r) for r in ["##-inv-00123-", "#ab", "- no-äöüß1 ", ""]])
print(top_items(["pen", "cup", "bag", "cup", "pen", "mug", "bag", "bag"], 3), top_items(["z", "a", "m", "b"], 2))
print([parse_qty(t) for t in [" 42\n", "+7", "1_000", "", " ", "4.0", "1__0", "_1", "1_", "+ 1", "0x10"]])
print([money(x) for x in [1234567.891, -1234.5, -999.0, 0.125, 999.999]])
print(heading("they're 3rd-party ITEMS"), heading("élan vital"))
