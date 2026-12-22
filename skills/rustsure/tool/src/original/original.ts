import { once, show } from "./recorder.ts";

// 1. Import the original code, for example: import { total } from "../../legacy/prices.ts";
// 2. Call every function 3 or 4 times, with different input. This line calls total(12.5, -3):
//    show("total", total, 12.5, -3);
//    Use once(...) in place of show(...) for something that remembers its calls, such as a counter.
