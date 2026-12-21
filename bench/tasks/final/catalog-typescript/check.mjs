// Prints what the original gives for the values in hidden.rs.
import * as c from "./start/legacy/catalog.ts";
console.log([[5, 4], [4, 4, 5], [-0.25], [0.25], []].map(c.rating));
console.log(c.column("tea", 6), c.column("green tea", 5), c.column("čaj 🍵", 8), c.column("🍵🍵", 4));
console.log(c.tags(" b, a,,B ,a, é,z"), c.tags(""));
console.log(["12,50", "", "  7 ", "1,2,3", "x", "1e3", "-0,5", ".5", "5.", "+3", "12 50", "0x1F"].map(c.price));
console.log(c.link("/s", [["q", "tea & čaj"], ["page", null], ["sort", ""], ["a b", "(1)!*'~"]]), c.link("/s", [["x", null]]));
console.log([null, 0, 99, 100, -1].map(c.stockLabel), ["1.2.3", "1.x", "", "2.0-beta.7", " 3"].map(c.versionParts));
