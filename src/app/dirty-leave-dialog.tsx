import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";

export function DirtyLeaveDialog({
  open,
  onCancel,
  onConfirm,
}: {
  open: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <Dialog
      open={open}
      onOpenChange={(visible) => {
        if (!visible) onCancel();
      }}
    >
      <DialogContent>
        <DialogTitle>当前页面含有未保存修改</DialogTitle>
        <DialogDescription>
          离开当前页面将丢弃尚未保存的修改。
        </DialogDescription>
        <DialogFooter>
          <Button variant="secondary" onClick={onCancel}>
            继续编辑
          </Button>
          <Button variant="destructive" onClick={onConfirm}>
            放弃未保存修改
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
