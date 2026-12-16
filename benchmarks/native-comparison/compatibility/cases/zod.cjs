const z=require("zod");console.log(z.object({n:z.number()}).parse({n:3}).n);
