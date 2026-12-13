import { pages } from "@/lib/navigation";
import { wiki } from "@/lib/wiki";
export const dynamic = "force-static";
export function GET() {
  return Response.json(pages.flatMap((p) => wiki(p).sections));
}
