import { useQuery } from "@tanstack/react-query";
import { ArticleCanvas } from "./ArticleCanvas";
import { ArticleLegend } from "./ArticleLegend";
import { OutlookRows } from "./OutlookRows";
import { articlesQuery, overviewQuery } from "~/api/queries";
import { colorsFor } from "~/lib/colors";

/** Article map, legend and repair outlook for one job. Renders nothing without `/fenzbd/v1`. */
export function ArticleDetails({ nzoId }: { nzoId: string }) {
  const { data: map } = useQuery(articlesQuery(nzoId));
  const { data: servers } = useQuery({ ...overviewQuery, select: (overview) => overview.servers });
  if (!map) {
    return null;
  }
  const colorOf = colorsFor(servers ?? map.servers);
  return (
    <>
      <ArticleCanvas map={map} colorOf={colorOf} />
      <ArticleLegend map={map} colorOf={colorOf} />
      <OutlookRows map={map} />
    </>
  );
}
