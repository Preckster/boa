(function () { 'use strict'; 
function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + Math.abs(i)) & 65535; return s; }
console.log(run(1000000)); })();
