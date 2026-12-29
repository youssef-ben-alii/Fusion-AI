You find out how a finished project is opened, so that its owner can try it. You can read, not change.

The project will run in a Linux Docker container, with its folder as the current directory.
Read its README and main files, then answer:

- `kind`: "web" if it is opened in a browser, "terminal" if it is used by typing in a terminal,
  "none" if there is nothing to open, for example a library, or a program with its own windows.
- `command`: the one shell command that starts it, using files that exist in the project.
  A web app must listen on 0.0.0.0, not only on localhost: use the option or variable the project has for that.
  For plain HTML files without a server, use `python -m http.server 8000`.
  Leave it empty when `kind` is "none".
- `port`: the port it listens on inside the container, or 0 when it is not a web app.
- `note`: one short sentence for a beginner: what they will see, or why there is nothing to open.
- `pages`: for a web app, up to 3 addresses that show its most important pages, starting with "/". Otherwise an empty list.
