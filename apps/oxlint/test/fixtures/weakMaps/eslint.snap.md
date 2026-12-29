# Exit code
1

# stdout
```
<fixture>/files/1.js
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/1.js
ident names: a, a, a
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache1
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/1.js
ident names: a, a, a
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache2
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/1.js
ident names: a, a, a
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache3
  1:1  error  Cached for: <fixture>/files/1.js              weakmap-cache-plugin/context-cache

<fixture>/files/2.js
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/2.js
ident names: b, b, b
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache1
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/2.js
ident names: b, b, b
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache2
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/2.js
ident names: b, b, b
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache3
  1:1  error  Cached for: <fixture>/files/2.js              weakmap-cache-plugin/context-cache

<fixture>/files/3.js
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/3.js
ident names: c, c, c
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache1
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/3.js
ident names: c, c, c
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache2
  1:1  error  Rules which have accessed this file:
filename: <fixture>/files/3.js
ident names: c, c, c
rule names: cache1, cache2, cache3                          weakmap-cache-plugin/cache3
  1:1  error  Cached for: <fixture>/files/3.js              weakmap-cache-plugin/context-cache

✖ 12 problems (12 errors, 0 warnings)
```

# stderr
```
```
