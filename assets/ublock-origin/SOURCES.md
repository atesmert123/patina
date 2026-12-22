# uBlock Origin filter data

`scripts/update-filters.py` makes `host-rules.txt`, `../filters/network.txt` and `../filters/cosmetic.txt` from these lists (last renewed on 22 December 2026):

- uBlock Origin filters, privacy, badware and unbreak: https://github.com/uBlockOrigin/uAssets
- EasyList and EasyPrivacy: https://easylist.to

`host-rules.txt` holds bare domain rules (`||domain.example^`). The other two hold address rules, exceptions and hiding rules that WebKit's content blocker can express. Rules that need scripts (scriptlets, procedural selectors), redirects or regular expressions are left out, and so are general hiding rules that slow down every page.

The uBlock Origin software is GPL-3.0; its license is included as `UBLOCK-GPL-3.0.txt`. The filter-list headers identify their respective data licenses and attribution requirements; see the upstream source folder for complete list provenance. These files are data derived from those lists, not the uBlock Origin extension runtime.
