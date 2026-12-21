"""Invoice helpers. In production since 2016."""
from collections import Counter


def split_minutes(minutes, block):
    """Full billing blocks and the rest. Corrections are negative."""
    return minutes // block, minutes % block


def vat(amount, rate):
    return round(amount * rate / 100, 2)


def short_ref(ref):
    return ref.strip("#- ")[-6:].upper()


def top_items(names, n):
    return [name for name, _ in Counter(names).most_common(n)]


def priciest(items):
    return max(items, key=lambda item: item[1])[0]


def parse_qty(text):
    try:
        return int(text)
    except ValueError:
        return None


def money(x):
    return f"{x:,.2f}"


def heading(name):
    return name.title()
