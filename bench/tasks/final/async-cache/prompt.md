Implement `Cache` in `src/lib.rs`. Keep the public signatures. It stands in front of a slow and expensive service.

- A loaded value is used for `ttl`, counted from the moment it arrived. Use tokio's clock.
- When many callers ask for the same key at the same time, the value is loaded once and all of them get it. Different keys do not wait for each other.
- An error is returned to everyone who waited for that load, and is not remembered: the next call loads again.
- `load` may panic. The callers then get an `Err`, and the key still works afterwards.
- A caller may give up while it waits (its future is dropped). That must not disturb the others who wait for the same key.
- Values that are too old do not stay in memory for ever.
