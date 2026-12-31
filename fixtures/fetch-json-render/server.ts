// A small JSON API for a page that renders what it fetches.

const items = () => [
  { id: 1, name: "Tea", stock: 12 },
  { id: 2, name: "Coffee", stock: 0 },
  { id: 3, name: "抹茶", stock: 5 },
];

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8" },
  });

export default async (request: Request): Promise<Response | undefined> => {
  const url = new URL(request.url);
  switch (`${request.method} ${url.pathname}`) {
    case "GET /api/items":
      return json(items());
    case "POST /api/orders": {
      // Echoes the order, the way an API confirms what it stored.
      const order = await request.json();
      const item = items().find((candidate) => candidate.id === order.item);
      if (!item) return json({ error: "No such item" }, 404);
      if (item.stock < order.quantity) return json({ error: `${item.name} is out of stock` }, 409);
      return json({ confirmation: `Ordered ${order.quantity} × ${item.name}` }, 201);
    }
  }
  return undefined;
};
