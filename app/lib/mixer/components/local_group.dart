import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../core/channel_views.dart' show DynKind, ParameterGrid;
import '../../core/local_group.dart';
import '../../ui/console.dart';
import '../design.dart';

part 'local_group_editor.dart';
part 'local_group_levels.dart';
part 'local_group_thresholds.dart';

enum _GroupAction { edit, create, thresholds }

Future<void> showLocalGroups(BuildContext context, LocalGroupStore store, LocalGroupMenu menu) async {
  if (!store.localGroupsCurrent(menu)) return;
  try {
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _InputGroups(store, menu),
    );
  } finally {
    store.closeLocalGroups(menu);
  }
}

class _InputGroups extends StatefulWidget {
  final LocalGroupStore store;
  final LocalGroupMenu menu;
  const _InputGroups(this.store, this.menu);

  @override
  State<_InputGroups> createState() => _InputGroupsState();
}

class _InputGroupsState extends State<_InputGroups> {
  LocalGroupStore get store => widget.store;
  LocalGroupMenu get menu => widget.menu;
  bool get current => store.localGroupsCurrent(menu);
  List<MonitorGroup> groups = const [];
  MonitorGroup? active, draft;
  List<String>? thresholdKeys;
  LocalGroupCapture? capture;
  LocalGroupReceipt? receipt;
  String? notice;
  bool editor = false, reading = false, writing = false, keeping = false, stopping = false;
  bool get busy => reading || writing || keeping;

  @override
  void initState() {
    super.initState();
    _load(null);
  }

  void _load(String? id) {
    try {
      groups = store.localGroups(menu);
      active = groups.where((g) => g.id == id).firstOrNull ?? groups.firstOrNull;
      editor = active == null;
      if (active case final target?) _read(target);
    } on MonitorGroupException catch (e) {
      notice = e.message;
      editor = false;
      active = null;
    }
  }

  Future<void> _read(MonitorGroup target) async {
    if (!mounted || busy || !current || receipt != null) return;
    setState(() {
      active = target;
      capture = null;
      reading = true;
      notice = null;
    });
    try {
      final fresh = await store.captureLocalGroup(menu, target);
      if (!mounted || !current) return;
      capture = fresh;
      fresh.expired.then((_) {
        if (!mounted || busy || !identical(capture, fresh)) return;
        setState(() {
          capture = null;
          notice = 'Inputs changed or review expired';
        });
      });
    } on MonitorGroupException catch (e) {
      notice = e.message;
    } finally {
      if (mounted) setState(() => reading = false);
    }
  }

  void _thresholds(List<String> keys) {
    if (busy || !current || receipt != null || store.processorGroups.unavailable(menu, keys) != null) {
      return;
    }
    FocusScope.of(context).unfocus();
    setState(() {
      thresholdKeys = List.unmodifiable(keys);
      capture = null;
      notice = null;
    });
  }

  // Keep an unsaved name and selection when returning from a temporary edit.
  Widget _pages(Widget body) => Stack(
    fit: StackFit.expand,
    children: [
      ExcludeFocus(
        excluding: thresholdKeys != null,
        child: Offstage(offstage: thresholdKeys != null, child: body),
      ),
      if (thresholdKeys case final keys?)
        _GroupThresholds(
          store: store,
          menu: menu,
          inputs: keys,
          back: () {
            store.processorGroups.close(menu);
            setState(() => thresholdKeys = null);
            if (current && !editor && active != null) _read(active!);
          },
        ),
    ],
  );

  void _edit(MonitorGroup? item) {
    if (busy || !current || receipt != null) return;
    setState(() {
      notice = null;
      capture = null;
      draft = item;
      editor = true;
    });
  }

  String _message(MonitorGroupException error) {
    if (error is! LocalGroupException || error.pending == null) {
      return error.message;
    }
    if (!menu.identities.containsKey(error.pending)) return error.message;
    final input = menu.unit(error.pending!).map((key) => menu.identities[key]).join(' + ');
    return error.confirmed.isEmpty ? 'Check $input' : '${error.confirmed.length} verified · Check $input';
  }

  Future<void> _apply(LocalGroupCapture shown, int? choice) async {
    if (busy || !current || !identical(shown, capture)) return;
    setState(() {
      writing = true;
      notice = null;
    });
    try {
      final result = await (choice == null
          ? store.muteLocalGroup(shown)
          : store.moveLocalGroup(shown, choice));
      if (!mounted || !current) return;
      receipt = result;
      result.expired.then((_) {
        if (!mounted || busy || !identical(result, receipt)) return;
        setState(() {
          receipt = null;
          notice = 'Restore unavailable · Check inputs';
        });
      });
    } on MonitorGroupException catch (e) {
      notice = _message(e);
    } finally {
      if (mounted) {
        setState(() {
          capture = null;
          writing = false;
          stopping = false;
        });
      }
    }
  }

  Future<void> _finish(LocalGroupReceipt shown, {required bool restore}) async {
    if (busy || !current || !identical(shown, receipt)) return;
    setState(() {
      writing = restore;
      keeping = !restore;
      notice = null;
    });
    try {
      if (restore) {
        await store.restoreLocalGroup(shown);
      } else {
        await store.keepLocalGroup(shown);
      }
      receipt = null;
    } on MonitorGroupException catch (e) {
      if (!store.localReceiptCurrent(shown)) receipt = null;
      notice = _message(e);
    } finally {
      if (mounted) {
        setState(() {
          writing = false;
          keeping = false;
          stopping = false;
        });
      }
    }
    if (mounted && current && notice == null) await _read(shown.capture.group);
  }

  void _stop() {
    if (!writing || stopping) return;
    setState(() => stopping = true);
    store.stopLocalGroup(menu);
  }

  Widget _header(ConsolePalette colors, bool live) {
    final canEdit = live && !busy && receipt == null && active != null;
    final label = active?.name ?? 'Groups';
    return Row(
      children: [
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12),
          child: Icon(
            receipt == null ? Icons.groups_outlined : Icons.check_circle_outline,
            size: 21,
            color: receipt == null ? colors.accent : colors.accent,
            semanticLabel: receipt == null ? 'Groups' : 'Verified',
          ),
        ),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                menu.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: mixerType(context, 11, color: colors.mutedText),
              ),
              if (groups.length > 1 && canEdit)
                DropdownButtonHideUnderline(
                  child: DropdownButton<String>(
                    isDense: true,
                    isExpanded: true,
                    value: active?.id,
                    style: mixerType(context, 16, weight: FontWeight.w600),
                    items: [
                      for (final item in groups)
                        DropdownMenuItem(
                          value: item.id,
                          child: Text(item.name, maxLines: 1, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: (id) {
                      if (id != null && active?.id != id) {
                        _read(groups.firstWhere((g) => g.id == id));
                      }
                    },
                  ),
                )
              else
                Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: mixerType(context, 16, weight: FontWeight.w600),
                ),
            ],
          ),
        ),
        if (canEdit)
          Builder(
            builder: (anchor) => ConsoleIconButton(
              label: 'Group actions',
              onPressed: () async {
                final target = active!;
                final reason = menu.compatible(target)
                    ? store.processorGroups.unavailable(menu, target.strips)
                    : 'Links changed';
                final action = await showAnchoredMenu<_GroupAction>(anchor, [
                  PopupMenuItem(
                    value: _GroupAction.thresholds,
                    enabled: reason == null,
                    child: Text(_thresholdLabel(reason)),
                  ),
                  const PopupMenuItem(value: _GroupAction.edit, child: Text('Edit group')),
                  const PopupMenuItem(value: _GroupAction.create, child: Text('New group')),
                ]);
                if (!mounted || action == null || !identical(active, target)) return;
                if (action == _GroupAction.thresholds) {
                  _thresholds(target.strips);
                } else {
                  _edit(action == _GroupAction.create ? null : target);
                }
              },
              child: const Icon(Icons.more_horiz, size: 22),
            ),
          ),
        if (!writing && !keeping && (receipt == null || !live))
          ConsoleIconButton(
            label: 'Close',
            onPressed: () => Navigator.pop(context),
            child: const Icon(Icons.close, size: 21),
          ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final colors = ConsolePalette.of(context);
      final live = current;
      final verified = receipt, fresh = capture, selected = active;
      final warning = live ? notice : 'Mix changed. Reopen groups';
      final rows = selected?.strips.length ?? 0;
      final linksChanged = selected != null && !menu.compatible(selected);
      final height = thresholdKeys != null
          ? (190 + thresholdKeys!.length * 52).clamp(286, 530).toDouble()
          : editor
          ? 470.0
          : (192 + rows * 49 + (warning == null ? 0 : 40)).clamp(270, 548).toDouble();
      return PopScope(
        canPop: !writing && !keeping && (verified == null || !live),
        onPopInvokedWithResult: (popped, _) {
          if (!popped) _stop();
        },
        child: Dialog(
          insetPadding: const EdgeInsets.all(14),
          shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
          clipBehavior: Clip.antiAlias,
          backgroundColor: colors.panel,
          child: LayoutBuilder(
            builder: (context, bounds) => SingleChildScrollView(
              child: SizedBox(
                width: 412,
                height: bounds.maxHeight.clamp(266.0, height).toDouble(),
                child: _pages(editor && live
                    ? _LocalEditor(
                        key: ValueKey(draft?.id),
                        store: store,
                        menu: menu,
                        groups: groups,
                        target: draft,
                        thresholds: _thresholds,
                        cancel: () {
                          if (active == null) {
                            Navigator.pop(context);
                            return;
                          }
                          setState(() => editor = false);
                          _read(active!);
                        },
                        saved: (id) {
                          if (!mounted) return;
                          setState(() => draft = null);
                          _load(id);
                        },
                      )
                    : Column(
                        children: [
                          SizedBox(height: 56, child: _header(colors, live)),
                          SizedBox(
                            height: 2,
                            child: busy
                                ? LinearProgressIndicator(color: colors.accent)
                                : Divider(height: 1, color: colors.line),
                          ),
                          if (warning != null)
                            Padding(
                              padding: const EdgeInsets.fromLTRB(12, 9, 12, 4),
                              child: Semantics(
                                liveRegion: true,
                                child: Text(
                                  warning,
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                  style: mixerType(context, 13, color: colors.amber),
                                ),
                              ),
                            ),
                          if (live && (verified != null || fresh != null))
                            Expanded(
                              child: _GroupLevels(
                                key: ObjectKey(verified ?? fresh),
                                capture: verified?.capture ?? fresh!,
                                receipt: verified,
                                busy: busy,
                                onApply: _apply,
                                finish: (restore) => _finish(verified!, restore: restore),
                              ),
                            )
                          else if (live && selected != null)
                            Expanded(
                              child: ListView(
                                padding: const EdgeInsets.all(12),
                                children: [
                                  for (final key in selected.strips)
                                    Padding(
                                      padding: const EdgeInsets.symmetric(vertical: 8),
                                      child: Text(
                                        menu.label(key),
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: mixerType(context, 14, color: colors.mutedText),
                                      ),
                                    ),
                                ],
                              ),
                            )
                          else
                            const Spacer(),
                          if (writing)
                            Padding(
                              padding: const EdgeInsets.all(12),
                              child: SizedBox(
                                width: double.infinity,
                                child: ConsoleButton(
                                  label: stopping ? 'Stopping' : 'Stop',
                                  icon: Icons.stop,
                                  variant: ConsoleButtonVariant.destructive,
                                  onPressed: stopping ? null : _stop,
                                ),
                              ),
                            )
                          else if (live && !busy && selected != null && fresh == null && verified == null)
                            Padding(
                              padding: const EdgeInsets.all(12),
                              child: SizedBox(
                                width: double.infinity,
                                child: ConsoleButton(
                                  label: linksChanged ? 'Edit group' : 'Read again',
                                  icon: linksChanged ? Icons.edit_outlined : Icons.refresh,
                                  onPressed: linksChanged ? () => _edit(selected) : () => _read(selected),
                                ),
                              ),
                            ),
                        ],
                      )),
              ),
            ),
          ),
        ),
      );
    },
  );
}
