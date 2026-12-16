const dayjs = require('dayjs');
const start = dayjs('2024-02-28');
console.log(start.add(1, 'day').format('YYYY-MM-DD'), start.daysInMonth());
console.log(start.add(2, 'day').diff(start, 'day'));
