"""Small helpers of the payroll report."""


def week_index(day, start):
    """Week of a day, counted from the start day. Earlier weeks are negative."""
    return (day - start) // 7


def average(hours):
    return round(sum(hours) / len(hours), 1) if hours else None


def initials(name):
    return "".join(part[0] for part in name.split()).upper()


def mask(account):
    return "*" * (len(account) - 4) + account[-4:]


def chunks(code, width):
    return [code[i:i + width] for i in range(0, len(code), width)]


def by_department(rows):
    groups = {}
    for department, name in rows:
        groups.setdefault(department, []).append(name)
    return list(groups.items())


def ranking(scores):
    return [name for name, score in sorted(scores, key=lambda s: s[1], reverse=True)]


def share(part, total):
    return f"{part / total:.1%}" if total else "n/a"


def yes(text):
    return text.strip().lower() in ("y", "yes", "true", "1")
