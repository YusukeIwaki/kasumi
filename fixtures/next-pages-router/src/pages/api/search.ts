import type { NextApiRequest, NextApiResponse } from "next";
import { search } from "../../lib/articles";

export default function handler(request: NextApiRequest, response: NextApiResponse) {
  response.status(200).json({ articles: search(String(request.query.q ?? "")) });
}
