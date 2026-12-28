(function () { 'use strict'; function add(a, b) { return a + b; }
function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + add(i, 1)) & 65535; return s; }
console.log(run(1000000)); })();
