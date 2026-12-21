// Prints what the original gives for the values in hidden.rs.
import * as b from "./start/legacy/board.ts";
console.log([2.5, -2.5, -2.51, -0.4].map(b.trend));
console.log(b.exportOrder([10, 9, 1, 100, -5, 25]));
console.log([["hello!", 5], ["žluťoučký", 9], ["🦀🦀🦀", 6], ["🦀🦀🦀", 5], ["ab", 1]].map(([t, n]) => b.preview(t, n)));
console.log(b.slot("Ana", 12), b.slot("a much longer player name", 12), b.slot("Žofie 🦀", 1000), b.slot("", 7), b.slot("polygenelubricants", 1000));
console.log(b.totals([["red", 5], ["10", 1], ["blue", 2], ["2", 4], ["red", -1], ["007", 3]]));
console.log([undefined, "", "7", " 12abc", "0", "abc", "-3", "2.9", "+4"].map(b.page));
