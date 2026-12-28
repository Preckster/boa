(function () { 'use strict'; const o = { k: 1, m(a) { return a + this.k; } };
function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + (i + o.k)) & 65535; return s; }
console.log(run(1000000)); })();
