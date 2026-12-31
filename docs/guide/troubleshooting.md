# When something does not work

<Status is="partly">

This page grows with Mountli. It covers what can go wrong today.

</Status>

## “Mountli is already running with this data”

Two processes must never write the same database, so the second one stops. Close the app, or stop `mountli serve` with Ctrl+C. After a crash there is nothing to clean up: the system releases the lock by itself.

## “This data was written by a newer version”

You opened the data with an older Mountli than before. It refuses, because it could damage what it does not understand. Install the newer version again.

## “This page needs its full address”

The address that `mountli serve` prints ends with a `#` and a long secret. Open the complete address. If you closed the terminal, start `mountli serve` again for a new one.

## “Mountli cannot listen on port 8717”

Another program uses the port. Choose any free one:

```bash
mountli serve --port 0
```

## The window stays empty on Linux

Some graphics drivers have trouble with the web view of the system. Start Mountli once like this:

```bash
WEBKIT_DISABLE_DMABUF_RENDERER=1 mountli-app
```

If this helps, please [tell us](https://github.com/eliasthecactus/mountli/issues) which graphics card and distribution you use.

## Report a problem

[Open an issue](https://github.com/eliasthecactus/mountli/issues) with the version, your system, and what you did. For a [security problem](/security#report-a-problem), use the private way instead.
