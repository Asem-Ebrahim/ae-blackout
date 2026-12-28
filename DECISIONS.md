# Decisions

## Simulate requests, not averages

A formula for average load says that the example shop is fine: the database is busy 6% of the time. The outage comes from order and timing: requests that wait, give up and are sent again. So the engine follows every single request through workers, connection pools, timeouts and retries.

## Exact numbers

Time is counted in whole microseconds and random numbers come from a small generator with a fixed start. The same files give the same result in every browser and terminal. This is what makes a "before and after" comparison meaningful, and tests can check single numbers.

## Rust

The engine simulates more than a dozen complete minutes for every edit. It has to be fast in a browser tab and also run on a build server. Rust gives one source for both, and the browser file is about 0.4 MB.

There is one dependency, which reads YAML. The bridge to the browser is written by hand and has three functions, so no extra build tool is needed.

## Edits instead of rewritten files

Reading a YAML file and writing it again loses comments and order. Every suggestion therefore names a line and its new text. Everything else in the file stays as it is.

## Drawing on the graphics card

The city has hundreds of buildings with thousands of windows. They are not objects. A shader decides for every pixel whether it is a lit window. On slow graphics cards the page lowers the resolution by itself, and without 3D graphics the lists, the editor and the timeline still work.

## Trade-offs that are visible

Removing retries stops the outage, and it also means that a few more requests fail during a short crash. The numbers beside each change show this instead of hiding it.
