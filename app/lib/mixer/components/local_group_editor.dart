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
    final keys = menu.unitKeys({...menu.identities.keys, ...chosen});
    final selectedKeys = chosen.toList(growable: false);
    final reason = widget.store.processorGroups.unavailable(menu, selectedKeys);
    final warning = notice ??
        (changed.isNotEmpty
            ? 'Links changed. Clear highlighted inputs'
            : chosen.length >= 2 && reason != null ? _thresholdLabel(reason) : null);
    return PopScope(
      canPop: !saving,
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(
              AppDesign.spaceMd,
              AppDesign.spaceXs,
              AppDesign.spaceMd - AppDesign.keyAir,
              AppDesign.spaceXs,
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    widget.target == null ? 'New group' : 'Edit group',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: mixerType(context, 16, weight: FontWeight.w600),
                  ),
                ),
                Text(
                  '${chosen.length} / ${menu.maxMembers}',
                  style: mixerType(context, 13, color: chosen.length < 2 ? colors.mutedText : colors.accent),
                ),
                ConsoleIconButton(
                  label: 'Cancel',
                  onPressed: saving ? null : widget.cancel,
                  child: const Icon(Icons.close, size: 20),
                ),
              ],
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
            child: TextField(
              controller: name,
              enabled: !saving,
              maxLength: 48,
              textInputAction: TextInputAction.done,
              onChanged: (_) => setState(() => notice = null),
              decoration: const InputDecoration(hintText: 'Group name', counterText: '', isDense: true),
            ),
          ),
          if (warning != null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12),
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
          Expanded(
            child: ConsoleMoreBelow(child: ListView.builder(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              itemCount: keys.length,
              itemBuilder: (context, index) {
                final key = keys[index], unit = menu.unit(key);
                final selected = unit.any(chosen.contains), allowed = _available(key);
                final stale = changed.contains(key);
                final room = chosen.length + unit.length <= menu.maxMembers;
                final enabled = !saving && (selected || room && allowed);
                final color = !allowed || stale
                    ? colors.amber
                    : selected
                    ? colors.accent
                    : colors.mutedText;
                return Semantics(
                  checked: selected,
                  label: stale ? 'Remove changed inputs' : null,
                  enabled: enabled,
                  child: Ink(
                    key: ValueKey(key),
                    decoration: BoxDecoration(
                      color: selected ? colors.selected : colors.panel,
                      borderRadius: AppDesign.radius,
                    ),
                    child: InkWell(
                      borderRadius: AppDesign.radius,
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
                      child: SizedBox(
                        height: 46,
                        child: Row(
                          children: [
                            const SizedBox(width: 10),
                            Icon(
                              stale
                                  ? Icons.remove_circle_outline
                                  : !allowed
                                  ? Icons.lock_outline
                                  : selected
                                  ? Icons.check_circle
                                  : Icons.circle_outlined,
                              size: 19,
                              color: color,
                            ),
                            const SizedBox(width: 12),
                            if (unit.length > 1)
                              Padding(
                                padding: const EdgeInsets.only(right: 6),
                                child: Icon(Icons.link, color: color, size: 17, semanticLabel: 'Linked'),
                              ),
                            Expanded(
                              child: Text(
                                menu.unitLabel(key),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: mixerType(
                                  context,
                                  14,
                                  color: enabled ? colors.text : colors.mutedText,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                );
              },
            )),
          ),
          Padding(
            padding: const EdgeInsets.all(12),
            child: Row(
              children: [
                if (widget.target != null) ...[
                  ConsoleIconButton(
                    label: 'Delete group',
                    onPressed: saving ? null : () => _save(remove: true),
                    child: Icon(Icons.delete_outline, color: colors.readable(colors.mute), size: 20),
                  ),
                  const SizedBox(width: 8),
                ],
                if (chosen.length >= 2) ...[
                  Expanded(
                    child: ConsoleButton(
                      label: 'Thresholds',
                      onPressed: !saving && changed.isEmpty && reason == null
                          ? () => widget.thresholds(selectedKeys)
                          : null,
                    ),
                  ),
                  const SizedBox(width: 8),
                ],
                Expanded(
                  child: ConsoleButton(
                    label: chosen.length < 2 ? 'Select two inputs' : 'Save',
                    variant: valid && !saving ? ConsoleButtonVariant.primary : ConsoleButtonVariant.secondary,
                    onPressed: valid && !saving ? _save : null,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
