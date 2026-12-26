# Filter lists

`easylist.txt` is [EasyList](https://easylist.to/), unmodified, by
**The EasyList authors (https://easylist.to/)**. It is dual licensed under the
GPL v3 (or later) and
[CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) (or later);
Kalpa uses it under CC BY-SA. The rest of the browser has its own licence.

The browser converts it to WebKit's rules as it runs (`src/easylist.rs`,
ADR-0039). To update it: `lists/update.sh`, then build and run the tests.
