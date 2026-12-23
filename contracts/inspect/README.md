# aimer_inspect

A snapshot of a running application's widget tree, as plain data.

The application collects a [`Tree`] only when someone asks for one. It travels
as text ([`Tree::encode`] and `str::parse`) from the app to the tool that asked,
and [`Tree::outline`] prints it for a person, or an agent, to read.

This crate has no dependencies, so a tool can read snapshots without linking
the framework.

`Browser` is what an inspector shows of a tree, without any user interface: the
lines after folding, searching and filtering, and what there is to say about the
selected element. The terminal and window inspectors both draw it.

A `Node` also carries the `properties` its element reported, names and values as text.

`Status` is what an inspector polls an app for: whether the tree changed since it
was read, and what was picked in the app.

`Frames` are the timings of the frames an app drew, step by step, and `Vitals` what its process
costs and what it runs on.
