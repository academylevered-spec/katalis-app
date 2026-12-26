import { NextRequest, NextResponse } from 'next/server';
import { authenticateRequestAsync } from '@/lib/api-auth';
import { listCategoriesAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function GET(req: NextRequest) {
  const auth = await authenticateRequestAsync(req);
  if (!auth.ok) return auth.response;

  const { nodes, tree, syncVersion } = await listCategoriesAsync({
    includeHidden: false,
    includePending: false,
  });

  const publicNodes = nodes.map((c) => ({
    id: c.id,
    parentId: c.parentId,
    name: c.name,
    slug: c.slug,
    sortOrder: c.sortOrder,
    isActive: c.isActive,
    status: c.status,
    visualKey: c.visualKey,
  }));

  const publicTree = tree.map((group) => ({
    main: {
      id: group.main.id,
      parentId: group.main.parentId,
      name: group.main.name,
      slug: group.main.slug,
      sortOrder: group.main.sortOrder,
      isActive: group.main.isActive,
      status: group.main.status,
      visualKey: group.main.visualKey,
    },
    subcategories: group.subcategories.map((sub) => ({
      id: sub.id,
      parentId: sub.parentId,
      name: sub.name,
      slug: sub.slug,
      sortOrder: sub.sortOrder,
      isActive: sub.isActive,
      status: sub.status,
      visualKey: sub.visualKey,
      counts: sub.counts,
    })),
    counts: group.counts,
  }));

  return NextResponse.json(
    {
      ok: true,
      nodes: publicNodes,
      tree: publicTree,
      syncVersion,
    },
    { headers: NO_STORE_HEADERS }
  );
}
