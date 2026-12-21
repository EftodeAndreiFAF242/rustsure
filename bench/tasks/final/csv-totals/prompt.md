Write the command-line tool `totals`. It adds up a column of a CSV file per group. Use any crates you like.

```
totals --by COLUMN --sum COLUMN [FILE]
```

- Reads FILE, or standard input when FILE is missing or `-`. The first line has the column names. Fields may be quoted, and quoted fields may contain commas, quotes and line breaks.
- Amounts are money: a whole number or a number with one or two decimals, possibly negative.
- Prints `<group>,<total>` for each group, as valid CSV, sorted by group name. Totals always have two decimals.
- A row with an amount that is not valid stops the program: exit code 1, nothing on standard output, and a message on standard error with the line number of the row in the file.
- An unknown column or an unreadable file is exit code 1 with a message that names it. Wrong arguments are exit code 2.
