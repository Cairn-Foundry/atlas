// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useMemo, useRef, type ReactElement, type RefObject } from 'react';
import {
  Background,
  BackgroundVariant,
  Panel,
  ReactFlow,
  ReactFlowProvider,
  useReactFlow,
  type Node,
  type NodeProps,
  type NodeTypes,
  type Viewport,
} from '@xyflow/react';
import '@xyflow/react/dist/base.css';
import type { AgentView, FeatureView } from '@/lib/contract';
import type { BoardGroup } from '@/lib/board';
import { MAX_ZOOM, MIN_ZOOM, fitViewport, initialViewport, layoutBoard } from '@/lib/canvas';
import type { FilterKey } from '@/lib/filters';
import { useBricks } from '@/hooks/use-bricks';
import { useMessages } from '@/hooks/use-messages';
import { ArchivedWorkflows } from './ArchivedWorkflows';
import { BoardRow } from './BoardRow';
import { CanvasPopover } from './CanvasPopover';
import { FeatureHeader } from './FeatureHeader';
import { StrokeIcon } from './StrokeIcon';

interface RowNodeData extends Record<string, unknown> {
  agent: AgentView;
  filter: FilterKey;
  now: number;
  onOpenAgent: (agentId: string) => void;
}

type RowNode = Node<RowNodeData, 'row'>;

function RowNodeView({ data }: NodeProps<RowNode>): ReactElement {
  return <BoardRow agent={data.agent} filter={data.filter} now={data.now} onOpenAgent={data.onOpenAgent} />;
}

interface FrameNodeData extends Record<string, unknown> {
  feature: FeatureView;
  agents: AgentView[];
  isCollapsed: boolean;
  onToggleFeature: (featureId: string) => void;
}

type FrameNode = Node<FrameNodeData, 'frame'>;

/** A feature's frame, drawn under its rows: they are nodes of their own, placed inside it by lib/canvas. */
function FrameNodeView({ data }: NodeProps<FrameNode>): ReactElement {
  const messages = useMessages();
  return (
    <section aria-label={messages.feature.label(data.feature.title)} className="size-full rounded-[16px] border bg-background/60">
      <FeatureHeader feature={data.feature} agents={data.agents} isCollapsed={data.isCollapsed} onToggle={data.onToggleFeature} />
    </section>
  );
}

const nodeTypes: NodeTypes = { row: RowNodeView, frame: FrameNodeView };

/** Where the board was left: opening an agent unmounts the canvas, coming back puts the view where it was. */
let savedViewport: Viewport | null = null;

interface CanvasControlsProps {
  containerRef: RefObject<HTMLDivElement | null>;
}

function CanvasControls({ containerRef }: CanvasControlsProps): ReactElement {
  const messages = useMessages();
  const { zoomIn, zoomOut, getNodes, getNodesBounds, setViewport } = useReactFlow();
  const showAll = (): void => {
    const container = containerRef.current;
    if (!container) return;
    void setViewport(fitViewport(getNodesBounds(getNodes()), container.clientWidth, container.clientHeight), { duration: 200 });
  };
  const buttonClass =
    'flex size-10 items-center justify-center rounded-[10px] text-subtle transition-colors hover:bg-secondary hover:text-foreground';
  return (
    <Panel position="bottom-left" className="!m-4 flex gap-0.5 rounded-[12px] border bg-background p-1">
      <button type="button" aria-label={messages.board.zoomIn} className={buttonClass} onClick={() => void zoomIn({ duration: 150 })}>
        <StrokeIcon size={14} strokeWidth={1.4}>
          <path d="M7 2v10M2 7h10" />
        </StrokeIcon>
      </button>
      <button type="button" aria-label={messages.board.zoomOut} className={buttonClass} onClick={() => void zoomOut({ duration: 150 })}>
        <StrokeIcon size={14} strokeWidth={1.4}>
          <path d="M2 7h10" />
        </StrokeIcon>
      </button>
      <button type="button" aria-label={messages.board.showAll} className={buttonClass} onClick={showAll}>
        <StrokeIcon size={14} strokeWidth={1.4}>
          <path d="M2 5V2h3M9 2h3v3M12 9v3H9M5 12H2V9" />
        </StrokeIcon>
      </button>
    </Panel>
  );
}

/** The way back to the workflows that left the board. */
function ArchivesControl(): ReactElement {
  const messages = useMessages();
  const text = messages.board.archives;
  return (
    <Panel position="bottom-right" className="!m-4 rounded-[12px] border bg-background p-1">
      <CanvasPopover
        ariaLabel={text.title}
        widthClassName="w-[min(26rem,calc(100vw-2rem))]"
        trigger={
          <button
            type="button"
            className="nodrag nopan flex h-10 items-center rounded-[10px] px-3 text-xs text-subtle transition-colors hover:bg-secondary hover:text-foreground"
          >
            {text.button}
          </button>
        }
      >
        <ArchivedWorkflows />
      </CanvasPopover>
    </Panel>
  );
}

interface BoardCanvasProps {
  groups: readonly BoardGroup[];
  collapsedFeatureIds: ReadonlySet<string>;
  filter: FilterKey;
  now: number;
  onOpenAgent: (agentId: string) => void;
  onToggleFeature: (featureId: string) => void;
}

const STATIC_NODE = { draggable: false, selectable: false, connectable: false, focusable: false } as const;

/**
 * The board as a canvas, one row per agent and a frame around the agents of each feature: pan by
 * dragging or scrolling, zoom by pinch or ctrl + wheel; "Show all" fits it all.
 */
export function BoardCanvas({ groups, collapsedFeatureIds, filter, now, onOpenAgent, onToggleFeature }: BoardCanvasProps): ReactElement {
  const messages = useMessages();
  const bricks = useBricks();
  const layout = useMemo(() => layoutBoard(groups, collapsedFeatureIds, bricks), [groups, collapsedFeatureIds, bricks]);
  const nodes = useMemo<(FrameNode | RowNode)[]>(() => {
    const agents = new Map(groups.flatMap((group) => group.agents).map((agent) => [agent.id, agent]));
    const features = new Map(groups.flatMap((group) => (group.feature === null ? [] : [[group.feature.id, group] as const])));
    // Frames first: React Flow draws the nodes in order, so the rows land on top of them.
    const frames = layout.frames.flatMap((frame): FrameNode[] => {
      const group = features.get(frame.id);
      if (group?.feature == null) return [];
      return [
        {
          id: `feature:${frame.id}`,
          type: 'frame',
          position: frame.position,
          width: frame.width,
          height: frame.height,
          data: { feature: group.feature, agents: group.agents, isCollapsed: collapsedFeatureIds.has(frame.id), onToggleFeature },
          ...STATIC_NODE,
        },
      ];
    });
    const rows = layout.rows.flatMap((row): RowNode[] => {
      const agent = agents.get(row.id);
      if (agent === undefined) return [];
      return [{ id: row.id, type: 'row', position: row.position, width: row.width, height: row.height, data: { agent, filter, now, onOpenAgent }, ...STATIC_NODE }];
    });
    return [...frames, ...rows];
  }, [groups, layout, collapsedFeatureIds, filter, now, onOpenAgent, onToggleFeature]);
  const containerRef = useRef<HTMLDivElement>(null);

  return (
    <div ref={containerRef} role="region" aria-label={messages.board.canvasLabel} className="atlas-canvas size-full">
      <ReactFlowProvider>
        <ReactFlow
          nodes={nodes}
          edges={[]}
          nodeTypes={nodeTypes}
          nodesDraggable={false}
          nodesConnectable={false}
          nodesFocusable={false}
          edgesFocusable={false}
          elementsSelectable={false}
          panOnDrag
          panOnScroll
          zoomOnScroll={false}
          zoomOnPinch
          zoomOnDoubleClick={false}
          minZoom={MIN_ZOOM}
          maxZoom={MAX_ZOOM}
          proOptions={{ hideAttribution: true }}
          onInit={(instance) => {
            const { width, x } = layout.bounds;
            void instance.setViewport(savedViewport ?? initialViewport(width, containerRef.current?.clientWidth ?? width, x));
          }}
          onMoveEnd={(_event, viewport) => {
            savedViewport = viewport;
          }}
        >
          {/* React Flow's own dot pattern: its gap, size and grey. */}
          <Background variant={BackgroundVariant.Dots} gap={20} size={1} color="var(--board-dot)" bgColor="var(--board)" />
          <CanvasControls containerRef={containerRef} />
          <ArchivesControl />
        </ReactFlow>
      </ReactFlowProvider>
    </div>
  );
}
