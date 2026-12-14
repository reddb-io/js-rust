type Metrics = { dns?: number; tcp?: number; firstByte?: number; total?: number };
type Reply = { timings?: Metrics };
let reads = 0;
function elapsed(): number { reads++; return 12; }

function report(reply: Reply | undefined): void {
  const result = reply?.timings
    ? {
        dns: reply.timings?.dns,
        tcp: reply.timings?.tcp,
        ttfb: reply.timings?.firstByte,
        total: reply.timings?.total ? Math.round(reply.timings.total) : elapsed(),
      }
    : { total: elapsed() };
  console.log(result.total, result.dns, result.ttfb, Object.keys(result).join(","), reads);
}

report(undefined);
report({});
report({ timings: {} });
report({ timings: { dns: 3, firstByte: 7, total: 9.8 } });
