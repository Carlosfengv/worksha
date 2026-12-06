import { useMemo, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { availableProviderModelIds } from "@/features/providers/catalog";
import { protocolName } from "@/features/providers/display";
import type { Provider } from "@/features/providers/types";
import { EntityMark } from "@/shared/ui/entity-mark";

export interface SelectedServiceModel {
  providerId: string;
  providerName: string;
  model: string;
}

interface CandidateRow extends SelectedServiceModel {
  key: string;
  protocol: Provider["protocol"];
  alreadyAdded: boolean;
}

export function ModelPickerDialog({
  open,
  onOpenChange,
  providers,
  existing,
  currentCount,
  maxCount = 32,
  onAdd,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  providers: Provider[];
  existing: { providerId: string; model: string }[];
  currentCount: number;
  maxCount?: number;
  onAdd: (items: SelectedServiceModel[]) => void;
}) {
  const [query, setQuery] = useState("");
  const [providerFilter, setProviderFilter] = useState("all");
  const [hideAdded, setHideAdded] = useState(false);
  const [selectedKeys, setSelectedKeys] = useState<string[]>([]);

  const existingSet = useMemo(
    () => new Set(existing.map((item) => `${item.providerId}::${item.model}`)),
    [existing],
  );

  const configuredProviders = useMemo(
    () =>
      providers.filter(
        (provider) =>
          provider.configured && availableProviderModelIds(provider).length > 0,
      ),
    [providers],
  );

  const candidates = useMemo<CandidateRow[]>(
    () =>
      configuredProviders.flatMap((provider) =>
        availableProviderModelIds(provider).map((model) => {
          const key = `${provider.id}::${model}`;
          return {
            key,
            providerId: provider.id,
            providerName: provider.name,
            protocol: provider.protocol,
            model,
            alreadyAdded: existingSet.has(key),
          };
        }),
      ),
    [configuredProviders, existingSet],
  );

  const candidateByKey = useMemo(
    () => new Map(candidates.map((row) => [row.key, row])),
    [candidates],
  );

  const filtered = useMemo(() => {
    const keyword = query.trim().toLowerCase();
    return candidates.filter((row) => {
      if (providerFilter !== "all" && row.providerId !== providerFilter)
        return false;
      if (hideAdded && row.alreadyAdded) return false;
      if (!keyword) return true;
      return (
        row.model.toLowerCase().includes(keyword) ||
        row.providerName.toLowerCase().includes(keyword) ||
        protocolName(row.protocol).toLowerCase().includes(keyword)
      );
    });
  }, [candidates, hideAdded, providerFilter, query]);

  const remainingCapacity = Math.max(0, maxCount - currentCount);
  const selectedSet = useMemo(() => new Set(selectedKeys), [selectedKeys]);
  const selectableFiltered = useMemo(
    () => filtered.filter((row) => !row.alreadyAdded),
    [filtered],
  );
  const selectedFilteredCount = selectableFiltered.filter((row) =>
    selectedSet.has(row.key),
  ).length;
  const allFilteredSelected =
    selectableFiltered.length > 0 &&
    selectedFilteredCount === selectableFiltered.length;
  const someFilteredSelected =
    selectedFilteredCount > 0 && !allFilteredSelected;

  const resetAndClose = (nextOpen: boolean) => {
    if (!nextOpen) {
      setQuery("");
      setProviderFilter("all");
      setHideAdded(false);
      setSelectedKeys([]);
    }
    onOpenChange(nextOpen);
  };

  const toggleRow = (key: string) => {
    setSelectedKeys((prev) => {
      if (prev.includes(key)) return prev.filter((item) => item !== key);
      if (prev.length >= remainingCapacity) return prev;
      return [...prev, key];
    });
  };

  const toggleAllFiltered = () => {
    if (allFilteredSelected) {
      const visible = new Set(selectableFiltered.map((row) => row.key));
      setSelectedKeys((prev) => prev.filter((key) => !visible.has(key)));
      return;
    }
    setSelectedKeys((prev) => {
      const next = [...prev];
      const set = new Set(next);
      for (const row of selectableFiltered) {
        if (next.length >= remainingCapacity) break;
        if (!set.has(row.key)) {
          set.add(row.key);
          next.push(row.key);
        }
      }
      return next;
    });
  };

  const confirm = () => {
    const items = selectedKeys
      .map((key) => candidateByKey.get(key))
      .filter((row): row is CandidateRow => !!row && !row.alreadyAdded)
      .map(({ providerId, providerName, model }) => ({
        providerId,
        providerName,
        model,
      }));
    if (items.length === 0) return;
    onAdd(items);
    resetAndClose(false);
  };

  return (
    <Dialog open={open} onOpenChange={resetAndClose}>
      <DialogContent size="lg" className="flex max-h-[85dvh] flex-col">
        <DialogHeader>
          <DialogTitle>添加模型</DialogTitle>
          <DialogDescription>
            从已配置供应商的启用模型中勾选加入候选链，支持按名称搜索和按供应商筛选。
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-wrap items-center gap-2">
          <div className="min-w-48 flex-1">
            <Input
              aria-label="搜索可用模型"
              placeholder="搜索模型名称、ID 或供应商…"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
          </div>
          <div className="w-44 shrink-0">
            <Select
              value={providerFilter}
              onValueChange={(value) => setProviderFilter(value ?? "all")}
            >
              <SelectTrigger
                aria-label="按供应商筛选"
                placeholder="全部供应商"
              />
              <SelectContent>
                <SelectItem value="all">全部供应商</SelectItem>
                {configuredProviders.map((provider) => (
                  <SelectItem key={provider.id} value={provider.id}>
                    {provider.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <label className="inline-flex cursor-pointer items-center gap-2 text-label text-fg-muted">
            <Checkbox
              aria-label="仅看未加入"
              checked={hideAdded}
              onCheckedChange={(checked) => setHideAdded(Boolean(checked))}
            />
            <span>仅看未加入</span>
          </label>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto">
          <Table variant="bordered" size="sm" aria-label="可选模型列表">
            <TableHeader>
              <TableRow>
                <TableHead className="w-10">
                  <Checkbox
                    aria-label="全选当前筛选模型"
                    checked={
                      allFilteredSelected
                        ? true
                        : someFilteredSelected
                          ? "indeterminate"
                          : false
                    }
                    disabled={
                      selectableFiltered.length === 0 || remainingCapacity === 0
                    }
                    onCheckedChange={toggleAllFiltered}
                  />
                </TableHead>
                <TableHead>模型</TableHead>
                <TableHead>供应商</TableHead>
                <TableHead>协议</TableHead>
                <TableHead className="w-20">状态</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {filtered.length === 0 ? (
                <TableRow>
                  <TableCell
                    colSpan={5}
                    className="py-8 text-center text-fg-muted"
                  >
                    没有匹配的可用模型
                  </TableCell>
                </TableRow>
              ) : (
                filtered.map((row, index) => {
                  const checked = row.alreadyAdded || selectedSet.has(row.key);
                  const disabled =
                    row.alreadyAdded ||
                    (!selectedSet.has(row.key) &&
                      selectedKeys.length >= remainingCapacity);
                  return (
                    <TableRow
                      key={row.key}
                      index={index}
                      className={
                        disabled ? "opacity-70" : "cursor-pointer select-none"
                      }
                      onClick={() => {
                        if (!disabled) toggleRow(row.key);
                      }}
                    >
                      <TableCell onClick={(event) => event.stopPropagation()}>
                        <Checkbox
                          aria-label={`选择 ${row.providerName} / ${row.model}`}
                          checked={checked}
                          disabled={disabled}
                          onCheckedChange={() => toggleRow(row.key)}
                        />
                      </TableCell>
                      <TableCell>
                        <div className="flex items-center gap-2">
                          <EntityMark kind="model" name={row.model} size={14} />
                          <span className="break-all font-mono text-label text-fg-default">
                            {row.model}
                          </span>
                        </div>
                      </TableCell>
                      <TableCell className="text-fg-muted">
                        {row.providerName}
                      </TableCell>
                      <TableCell className="text-fg-muted">
                        {protocolName(row.protocol)}
                      </TableCell>
                      <TableCell>
                        {row.alreadyAdded ? (
                          <Badge size="sm" status="neutral">
                            已加入
                          </Badge>
                        ) : selectedSet.has(row.key) ? (
                          <Badge size="sm" status="info">
                            待添加
                          </Badge>
                        ) : (
                          <span className="text-label text-fg-subtle">
                            可选
                          </span>
                        )}
                      </TableCell>
                    </TableRow>
                  );
                })
              )}
            </TableBody>
          </Table>
        </div>

        <DialogFooter className="items-center justify-between gap-2 sm:justify-between">
          <p className="text-label text-fg-muted">
            已勾选 {selectedKeys.length} 个（添加后{" "}
            {currentCount + selectedKeys.length}/{maxCount}）
          </p>
          <div className="flex items-center gap-2">
            <Button variant="tertiary" onClick={() => resetAndClose(false)}>
              取消
            </Button>
            <Button disabled={selectedKeys.length === 0} onClick={confirm}>
              {selectedKeys.length > 0
                ? `添加已选（${selectedKeys.length}）`
                : "添加已选"}
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
