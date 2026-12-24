part of '../settings.dart';

/// How the mixer page of this device looks.
class _LayoutDetail extends StatelessWidget {
  final SettingsStore store;

  /// Null while no mixer is open.
  final VoidCallback? onEdit;
  final _OpenPage onOpen;
  const _LayoutDetail({
    required this.store,
    required this.onEdit,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    final layouts = store.layouts;
    final closed = layouts.unavailable;
    return ConsoleSections(
      children: [
        _Row(
          'Edit mixer',
          unavailableReason: onEdit == null ? 'Open a mixer first' : null,
          onTap: (_) => onEdit?.call(),
        ),
        _Row(
          'Setups',
          value: closed != null
              ? ''
              : [
                  for (final setup in layouts.setups)
                    if (setup.id == layouts.setup) setup.name,
                ].join(),
          unavailableReason: closed,
          onTap: (_) => onOpen(SettingsSection.setups),
        ),
        _Row(
          'Layout files',
          unavailableReason: layouts.hasPrevious ? null : closed,
          onTap: (_) => onOpen(SettingsSection.layoutFiles),
        ),
      ],
    );
  }
}

/// The layout of the mixer page, to keep or to use elsewhere.
class _LayoutFiles extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  const _LayoutFiles({required this.store, required this.toast});

  @override
  Widget build(BuildContext context) {
    final layouts = store.layouts;
    final ready = layouts.unavailable == null;
    Widget layout(String label, Future<void> Function() run) =>
        _Row(label, onTap: (_) => run());
    final backups = layouts.backups;
    if (!ready && !layouts.hasPrevious) {
      return const _Line('Open a mixer first');
    }
    return ConsoleSections(
      children: [
        if (ready)
          layout('Save to a file', () async {
            if (await layouts.save()) toast('Layout saved');
          }),
        if (ready && layouts.canShare)
          layout('Share', () async {
            if (await layouts.share()) toast('Layout shared');
          }),
        if (ready)
          layout('Open a file', () async {
            final picked = await layouts.pick();
            if (picked == null) return;
            if (!context.mounted) return;
            final open = await showConsoleConfirmation(
              context,
              title: 'Open this layout?',
              message:
                  '“${picked.name}” replaces the pages, strips, buttons and colors of this mixer. You can go back to the present layout.',
              confirmLabel: 'Open layout',
            );
            if (open == true) toast(await layouts.open(picked.file));
          }),
        if (ready)
          _Row('Starting layouts', onTap: (row) => _startFrom(context, row)),
        if (layouts.hasPrevious)
          layout('Go back to previous layout', () async {
            await layouts.goBack();
            toast('Previous layout is back');
          }),
        if (ready && backups.isNotEmpty)
          _Row(
            'Earlier layouts',
            onTap: (row) => _earlier(context, row, backups),
          ),
      ],
    );
  }

  Future<void> _startFrom(BuildContext context, BuildContext anchor) async {
    final start = await showAnchoredMenu<StartLayout>(anchor, [
      for (final start in StartLayout.values)
        PopupMenuItem(value: start, child: Text(start.label)),
    ]);
    if (start == null || !context.mounted) return;
    final open = await showConsoleConfirmation(
      context,
      title: 'Use this layout?',
      message:
          'The starting layout for ${start.label.toLowerCase()} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Use layout',
    );
    if (open != true) return;
    await store.layouts.startFrom(start);
    toast('${start.label} layout is on');
  }

  Future<void> _earlier(
    BuildContext context,
    BuildContext anchor,
    List<LayoutBackup> backups,
  ) async {
    String when(DateTime at) {
      final words = MaterialLocalizations.of(context);
      final time = words.formatTimeOfDay(
        TimeOfDay.fromDateTime(at),
        alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
      );
      final today = DateUtils.isSameDay(at, DateTime.now());
      return '${today ? 'Today' : words.formatShortMonthDay(at)}, $time';
    }

    final chosen = await showAnchoredMenu<LayoutBackup>(anchor, [
      for (final backup in backups)
        PopupMenuItem(
          value: backup,
          child: Text(
            '${when(backup.at)} · ${backup.setup}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (chosen == null || !context.mounted) return;
    final open = await showConsoleConfirmation(
      context,
      title: 'Open this layout?',
      message:
          'The layout from ${when(chosen.at)} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Open layout',
    );
    if (open == true) toast(await store.layouts.open(chosen.file));
  }
}

/// Named layouts of this mixer. A tap uses one.
class _LayoutSetups extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  const _LayoutSetups({required this.store, required this.toast});

  Future<String?> _name(BuildContext context, [LayoutSetup? setup]) async {
    final name = await showConsoleTextInput(
      context,
      title: setup == null ? 'New setup' : 'Rename setup',
      fieldLabel: 'Setup name',
      hintText: 'Person or venue',
      initialValue: setup?.name ?? '',
      confirmLabel: setup == null ? 'Add' : 'Rename',
      maxLength: 36,
      validate: (value) {
        final name = value.trim().toLowerCase();
        if (name.isEmpty) return 'Enter a name.';
        return store.layouts.setups.any(
              (other) =>
                  other.id != setup?.id && other.name.toLowerCase() == name,
            )
            ? 'Choose a different name.'
            : null;
      },
    );
    return name?.trim();
  }

  Future<void> _more(
    BuildContext context,
    BuildContext anchor,
    LayoutSetup setup,
    bool used,
  ) async {
    final layouts = store.layouts;
    final action = await showAnchoredMenu<Future<void> Function()>(anchor, [
      PopupMenuItem(
        value: () async {
          final name = await _name(context, setup);
          if (name != null) await layouts.renameSetup(setup, name);
        },
        child: const Text('Rename'),
      ),
      if (!used)
        PopupMenuItem(
          value: () async {
            final delete = await showConsoleConfirmation(
              context,
              title: 'Delete “${setup.name}”?',
              message: store.prefs.autoBackup
                  ? 'Its layout stays in Earlier layouts for a while.'
                  : 'Its layout is deleted with it.',
              confirmLabel: 'Delete setup',
            );
            if (delete != true) return;
            await layouts.deleteSetup(setup);
            toast('“${setup.name}” deleted');
          },
          child: const Text('Delete'),
        ),
    ]);
    await action?.call();
  }

  @override
  Widget build(BuildContext context) {
    final layouts = store.layouts;
    final now = layouts.setup;
    Widget row(LayoutSetup setup) {
      final used = setup.id == now;
      return _Row(
        setup.name,
        value: used ? 'In use' : '',
        onTap: (row) async {
          if (used) return _more(context, row, setup, used);
          await layouts.useSetup(setup);
          toast('“${setup.name}” is in use');
        },
        end: Builder(
          builder: (anchor) => _IconBtnInline(
            tooltip: 'Rename or delete ${setup.name}',
            icon: Icons.more_horiz,
            onTap: () => _more(context, anchor, setup, used),
          ),
        ),
      );
    }

    if (layouts.unavailable != null) return const _Line('Open a mixer first');
    return ConsoleSections(
      children: [
        _Row(
          'New setup',
          arrow: Icons.add,
          onTap: (_) async {
            final name = await _name(context);
            if (name == null) return;
            await layouts.addSetup(name);
            toast('“$name” is in use');
          },
        ),
        for (final setup in layouts.setups) row(setup),
      ],
    );
  }
}
