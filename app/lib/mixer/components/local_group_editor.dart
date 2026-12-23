part of 'local_group.dart';

class _LocalEditor extends StatefulWidget {
  final LocalGroupStore store;
  final LocalGroupMenu menu;
  final List<MonitorGroup> groups;
  final MonitorGroup? target;
  final VoidCallback cancel;
  final ValueChanged<List<String>> thresholds;
  final ValueChanged<String?> saved;

  const _LocalEditor({
    super.key,
    required this.store,
    required this.menu,
    required this.groups,
    required this.target,
    required this.cancel,
    required this.thresholds,
    required this.saved,
  });

  @override
  State<_LocalEditor> createState() => _LocalEditorState();
}

class _LocalEditorState extends State<_LocalEditor> {
  late final name = TextEditingController(text: widget.target?.name);
  late final chosen = <String>{...?widget.target?.strips};
  late final changed = _changedLinks();
  bool saving = false;
  String? notice;

  /// Rows the list has shown. They stay while it is open, so that nothing
  /// moves under a finger.
  final _listed = <String>{};

  @override
  void dispose() {
    name.dispose();
    super.dispose();
  }

  // Keep every old identity visible. A changed row can be removed, then
  // explicitly selected in its new form. Never auto-add a new partner.
  Set<String> _changedLinks() {
    final target = widget.target;
    if (target == null) return {};
    final saved = {
      for (final p in target.pairs)
        for (final key in [p.$1, p.$2]) key: p,
    };
    return {
      for (final key in target.strips)
        if (saved[key] != widget.menu.pair(key)) widget.menu.unit(key).first,
    };
  }

  bool _available(String key) => widget.store.localMemberAvailable(widget.menu, key);
  bool get valid =>
      name.text.trim().isNotEmpty &&
      chosen.length >= 2 &&
      chosen.length <= widget.menu.maxMembers &&
      changed.isEmpty &&
      widget.menu.selection(chosen.toList()) != null &&
      widget.menu.unitKeys(chosen).every(_available);

  Future<void> _save({bool remove = false}) async {
    if (saving || (!remove && !valid)) return;
    final target = widget.target;
    FocusScope.of(context).unfocus();
    if (remove) {
      if (target == null) return;
      final ok = await showConsoleConfirmation(
        context,
        title: 'Delete group?',
        message: target.name,
        confirmLabel: 'Delete',
        danger: true,
      );
      if (!ok || !mounted || saving) return;
    }
    if (!widget.store.localGroupsCurrent(widget.menu)) return;
    final id = target?.id ?? 'input-${DateTime.now().microsecondsSinceEpoch}';
    final groups = [...widget.groups];
    final index = groups.indexWhere((g) => g.id == id);
    if (remove) {
      if (index < 0) return;
      groups.removeAt(index);
    } else {
      final keys = chosen.toList(), pairs = widget.menu.selection(keys);
      if (pairs == null) return;
      final item = MonitorGroup(id: id, name: name.text.trim(), strips: keys, pairs: pairs);
      if (index < 0) {
        groups.add(item);
      } else {
        groups[index] = item;
      }
    }
    setState(() {
      saving = true;
      notice = null;
    });
    try {
      await widget.store.saveLocalGroups(widget.menu, groups);
      if (mounted) widget.saved(remove ? null : id);
    } on MonitorGroupException catch (e) {
      if (mounted) {
        setState(() {
          saving = false;
          notice = e.message;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = ConsolePalette.of(context);
    final menu = widget.menu;
    // An input that cannot join is left out, unless it is in the group.
    final keys = [
      for (final key in menu.unitKeys({...menu.identities.keys, ...chosen}))
        if (_listed.contains(key) ||
            menu.unit(key).any(chosen.contains) ||
            _available(key))
          key,
    ];
    _listed.addAll(keys);
    final selectedKeys = chosen.toList(growable: false);
    final reason = widget.store.processorGroups.unavailable(menu, selectedKeys);
    final warning = notice ??
        (changed.isNotEmpty
            ? 'Links changed. Clear highlighted inputs'
            : null);
    return PopScope(
      canPop: !saving,
      child: ConsoleSections(
        children: [
          ConsolePanelTitle(
            widget.target == null ? 'New group' : 'Edit group',
            busy: saving,
            actions: [
              ConsoleText(
                '${chosen.length} / ${menu.maxMembers}',
                role: ConsoleTextRole.smallLabel,
                tone: chosen.length < 2 ? ConsoleTextTone.muted : ConsoleTextTone.accent,
              ),
            ],
            end: ConsoleIconButton(
              label: 'Cancel',
              onPressed: saving ? null : widget.cancel,
              child: const Icon(Icons.close),
            ),
          ),
          ConsoleFieldRow(
            label: 'Name',
            hint: 'Group name',
            controller: name,
            enabled: !saving,
            maxLength: 48,
            onChanged: (_) => setState(() => notice = null),
          ),
          Expanded(
            child: ConsoleMoreBelow(
              child: ListView.separated(
                padding: EdgeInsets.zero,
                keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
                itemCount: keys.length,
                separatorBuilder: (_, _) => const ConsoleSectionLine(),
                itemBuilder: (context, index) {
                  final key = keys[index], unit = menu.unit(key);
                  final selected = unit.any(chosen.contains), allowed = _available(key);
                  final stale = changed.contains(key);
                  final room = chosen.length + unit.length <= menu.maxMembers;
                  final enabled = !saving && (selected || room && allowed);
                  return ConsoleCheckRow(
                    key: ValueKey(key),
                    label: menu.unitLabel(key),
                    semanticLabel: stale ? 'Remove changed inputs' : null,
                    checked: selected,
                    icon: stale || selected && !allowed
                        ? Icons.remove_circle_outline
                        : null,
                    iconColor: stale || selected && !allowed
                        ? colors.amber
                        : null,
                    onTap: !enabled
                        ? null
                        : () => setState(() {
                            if (selected) {
                              chosen.removeAll(unit);
                              changed.remove(key);
                            } else if (chosen.length + unit.length <= menu.maxMembers && _available(key)) {
                              chosen.addAll(unit);
                            }
                            notice = null;
                          }),
                    marks: [
                      if (unit.length > 1)
                        Icon(
                          Icons.link,
                          size: AppDesign.iconSize,
                          color: selected ? colors.accent : colors.mutedText,
                          semanticLabel: 'Linked',
                        ),
                    ],
                  );
                },
              ),
            ),
          ),
          if (warning != null) ConsolePanelNote(warning, tone: ConsoleTextTone.warning),
          ConsoleSectionRow(
            height: AppDesign.controlHeight,
            children: [
              if (widget.target != null)
                Expanded(
                  child: ConsoleKey(
                    label: 'Delete',
                    section: true,
                    height: AppDesign.controlHeight,
                    foreground: colors.readable(colors.mute),
                    onPressed: saving ? null : () => _save(remove: true),
                  ),
                ),
              // Always there, so the keys keep their places.
              Expanded(
                child: ConsoleKey(
                  label: 'Thresholds',
                  section: true,
                  height: AppDesign.controlHeight,
                  onPressed: !saving && chosen.length >= 2 && changed.isEmpty && reason == null
                      ? () => widget.thresholds(selectedKeys)
                      : null,
                  unavailableReason: saving
                      ? null
                      : chosen.length < 2
                      ? 'Choose at least two inputs'
                      : changed.isNotEmpty
                      ? 'Clear the changed inputs first'
                      : reason,
                ),
              ),
              Expanded(
                child: ConsoleKey(
                  label: 'Save',
                  section: true,
                  height: AppDesign.controlHeight,
                  onPressed: valid && !saving ? _save : null,
                  unavailableReason: saving
                      ? null
                      : name.text.trim().isEmpty
                      ? 'Name the group first'
                      : chosen.length < 2
                      ? 'Choose at least two inputs'
                      : changed.isNotEmpty
                      ? 'Clear the changed inputs first'
                      : 'A chosen input is not available',
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
