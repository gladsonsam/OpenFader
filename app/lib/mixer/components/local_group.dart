import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../core/channel_views.dart' show DynKind, ParameterGrid;
import '../../core/local_group.dart';
import '../../core/strip_name.dart';
import '../../ui/console.dart';
import '../design.dart';

part 'local_group_editor.dart';
part 'local_group_levels.dart';
part 'local_group_thresholds.dart';

/// One short text on a surface of its own.
class _GroupNote extends StatelessWidget {
  final String text;
  final ConsoleTextTone tone;
  const _GroupNote(this.text, {this.tone = ConsoleTextTone.warning});

  @override
  Widget build(BuildContext context) =>
      ConsoleSections(children: [ConsolePanelNote(text, tone: tone)]);
}

Future<void> showLocalGroups(BuildContext context, LocalGroupStore store, LocalGroupMenu menu) async {
  if (!store.localGroupsCurrent(menu)) return;
  try {
    await _offerSharing(context, store, menu);
    if (!context.mounted || !store.localGroupsCurrent(menu)) return;
    await showConsoleDialog<void>(
      context,
      barrierDismissible: false,
      builder: (_) => _InputGroups(store, menu),
    );
  } finally {
    store.closeLocalGroups(menu);
  }
}

/// Asks once about the groups that are saved on this device only.
Future<void> _offerSharing(BuildContext context, LocalGroupStore store, LocalGroupMenu menu) async {
  try {
    final groups = store.groupsToShare(menu);
    if (groups.isEmpty) return;
    final share = await showConsoleConfirmation(
      context,
      title: 'Share your groups?',
      message:
          '${groups.map((group) => group.name).join(', ')}\n\n'
          'Every device of this mixer can then use them. Otherwise they stay on this device.',
      confirmLabel: 'Share',
    );
    if (store.localGroupsCurrent(menu)) await store.shareGroups(menu, groups, share: share);
  } on MonitorGroupException catch (e) {
    if (context.mounted) showConsoleFeedback(context, e.message, problem: true);
  }
}

class _InputGroups extends StatefulWidget {
  final LocalGroupStore store;
  final LocalGroupMenu menu;
  const _InputGroups(this.store, this.menu);

  @override
  State<_InputGroups> createState() => _InputGroupsState();
}

const _notYours = 'You may not change shared groups';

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
          notice = 'Inputs changed. Open this again';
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
    dropFieldFocus(context);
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

  /// Gives a group of this device to every device.
  Future<void> _share(MonitorGroup item) async {
    if (busy || !current || receipt != null) return;
    setState(() {
      keeping = true;
      capture = null;
      notice = null;
    });
    String? failed;
    try {
      await store.shareGroups(menu, [item], share: true);
    } on MonitorGroupException catch (e) {
      failed = e.message;
    }
    if (!mounted) return;
    setState(() => keeping = false);
    if (!current) return;
    _load(item.id);
    if (failed != null) setState(() => notice = failed);
  }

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
    return error.confirmed.isEmpty ? 'Check $input' : '${error.confirmed.length} confirmed · Check $input';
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

  Future<void> _choose(BuildContext anchor, MonitorGroup now) async {
    final id = await showAnchoredMenu<String>(anchor, [
      for (final item in groups)
        CheckedPopupMenuItem(
          value: item.id,
          checked: item.id == now.id,
          child: Text(item.name, maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
    ]);
    if (!mounted || id == null || !identical(active, now) || id == now.id) {
      return;
    }
    final next = groups.where((g) => g.id == id).firstOrNull;
    if (next != null) await _read(next);
  }

  /// The open group, and what can be done with it as a whole.
  Widget _head(MonitorGroup target, bool live) {
    final canEdit = live && !busy && receipt == null;
    final mayEdit = store.canEditLocalGroup(menu, target);
    final thresholds =
        menu.compatible(target) &&
        store.processorGroups.unavailable(menu, target.strips) == null;
    return ConsoleSections(
      children: [
        ConsoleSectionBody(
          children: [
            Builder(
              builder: (anchor) => ConsoleChoiceRow(
                label: 'Group',
                value: target.name,
                onTap: canEdit ? () => _choose(anchor, target) : null,
              ),
            ),
            ConsoleKeys(
              leastWidth: AppDesign.touchTarget * 2,
              children: [
                ConsoleKey(
                  expand: true,
                  label: 'Edit',
                  semanticLabel: 'Edit group',
                  onPressed: canEdit && mayEdit ? () => _edit(target) : null,
                  unavailableReason: mayEdit ? null : _notYours,
                ),
                ConsoleKey(
                  expand: true,
                  label: 'New',
                  semanticLabel: 'New group',
                  onPressed: canEdit ? () => _edit(null) : null,
                ),
                if (thresholds)
                  ConsoleKey(
                    expand: true,
                    label: 'Thresholds',
                    horizontalPadding: AppDesign.spaceXs,
                    onPressed: canEdit
                        ? () => _thresholds(target.strips)
                        : null,
                  ),
              ],
            ),
          ],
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
          ? (370 + thresholdKeys!.length * 52).clamp(460, 640).toDouble()
          : editor
          ? 520.0
          : (390 + rows * 49).clamp(460, 640).toDouble();
      return PopScope(
        canPop: !writing && !keeping && (verified == null || !live),
        onPopInvokedWithResult: (popped, _) {
          if (!popped) _stop();
        },
        child: ConsolePanelFrame(
          title: 'Groups',
          maxWidth: 412,
          height: height,
          leastHeight: AppDesign.touchTarget * (thresholdKeys == null && editor ? 7 : 11),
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
                    : ConsoleToolPanelBody(
                        title: 'Groups · ${menu.title}',
                        busy: busy,
                        // It stays in its place while it cannot be used.
                        end: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (live && !busy && verified == null &&
                                selected != null && store.isUnsharedGroup(menu, selected))
                              ConsoleMoreKey(
                                actions: [
                                  ConsoleMoreAction(
                                    'Share group',
                                    Icons.devices_outlined,
                                    (_) => _share(selected),
                                    detail: 'For every device of this mixer',
                                    unavailableReason: store.mayShareGroups ? null : _notYours,
                                  ),
                                ],
                              ),
                            ConsoleIconButton(
                              label: 'Close',
                              onPressed: !writing && !keeping && (verified == null || !live)
                                  ? () => Navigator.pop(context)
                                  : null,
                              child: const Icon(Icons.close),
                            ),
                          ],
                        ),
                        keys: [
                          if (writing)
                            ConsoleKey(
                              expand: true,
                              label: stopping ? 'Stopping' : 'Stop',
                              icon: Icons.stop,
                              foreground: colors.readable(colors.mute),
                              onPressed: stopping ? null : _stop,
                            )
                          else if (live && !busy && selected != null && fresh == null && verified == null)
                            ConsoleKey(
                              expand: true,
                              label: linksChanged ? 'Edit group' : 'Read again',
                              onPressed: !linksChanged
                                  ? () => _read(selected)
                                  : store.canEditLocalGroup(menu, selected)
                                  ? () => _edit(selected)
                                  : null,
                              unavailableReason: _notYours,
                            ),
                        ],
                        children: [
                          if (selected != null) _head(selected, live),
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
                            ConsolePanelList(
                              itemCount: selected.strips.length,
                              itemBuilder: (_, index) => Padding(
                                padding: AppDesign.panelPadding,
                                child: ConsoleText(
                                  menu.label(selected.strips[index]),
                                  tone: ConsoleTextTone.muted,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                            )
                          else
                            const Expanded(child: SizedBox.expand()),
                          if (warning != null) _GroupNote(warning),
                        ],
                      )),
        ),
      );
    },
  );
}
