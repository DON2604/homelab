import 'dart:ui';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:homelab_mobile/core/theme/app_theme.dart';
import 'package:homelab_mobile/features/gallery/presentation/providers/media_provider.dart';
import 'package:homelab_mobile/features/gallery/presentation/widgets/media_grid.dart';

/// Photos or videos folder — a Material 3 scaffold with a frosted-glass
/// SliverAppBar and an infinite-scroll grid. Opened from the home screen,
/// which sets [mediaFilterProvider] to [filter] first.
class GalleryScreen extends ConsumerWidget {
  const GalleryScreen({super.key, required this.filter});

  final MediaFilter filter;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final total = ref.watch(mediaNotifierProvider).valueOrNull?.total ?? 0;

    return Scaffold(
      backgroundColor: AppTheme.background,
      body: RefreshIndicator(
        color: AppTheme.accent,
        backgroundColor: AppTheme.surface,
        displacement: 80,
        onRefresh: () => ref.read(mediaNotifierProvider.notifier).refresh(),
        child: NestedScrollView(
          headerSliverBuilder: (context, innerBoxIsScrolled) => [
            _GalleryAppBar(
              title: filter.label,
              total: total,
              innerBoxIsScrolled: innerBoxIsScrolled,
            ),
          ],
          body: const MediaGrid(),
        ),
      ),
    );
  }
}

// ── App Bar ───────────────────────────────────────────────────────────────────

class _GalleryAppBar extends StatelessWidget {
  const _GalleryAppBar({
    required this.title,
    required this.total,
    required this.innerBoxIsScrolled,
  });

  final String title;
  final int total;
  final bool innerBoxIsScrolled;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final muted = AppTheme.onSurface.withAlpha(128);

    return SliverAppBar(
      pinned: true,
      floating: false,
      backgroundColor: Colors.transparent,
      forceElevated: innerBoxIsScrolled,
      flexibleSpace: ClipRRect(
        child: BackdropFilter(
          filter: ImageFilter.blur(sigmaX: 20, sigmaY: 20),
          child: Container(
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                colors: [
                  AppTheme.background.withAlpha(230),
                  AppTheme.background.withAlpha(120),
                ],
              ),
            ),
          ),
        ),
      ),
      title: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            title,
            style: theme.textTheme.titleLarge?.copyWith(fontSize: 20),
          ),
          if (total > 0)
            Text(
              '$total items',
              style: theme.textTheme.labelSmall?.copyWith(
                color: AppTheme.onSurface.withAlpha(153),
              ),
            ),
        ],
      ),
      bottom: PreferredSize(
        preferredSize: const Size.fromHeight(60),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
          child: Container(
            height: 40,
            decoration: BoxDecoration(
              color: AppTheme.surface.withAlpha(204),
              borderRadius: BorderRadius.circular(20),
              border: Border.all(color: AppTheme.outline.withAlpha(51)),
            ),
            alignment: Alignment.center,
            child: TextField(
              textAlignVertical: TextAlignVertical.center,
              style: theme.textTheme.bodyMedium,
              decoration: InputDecoration(
                isDense: true,
                hintText: 'Search media...',
                hintStyle: theme.textTheme.bodyMedium?.copyWith(color: muted),
                prefixIcon: Icon(Icons.search, size: 20, color: muted),
                border: InputBorder.none,
                contentPadding: EdgeInsets.zero,
              ),
            ),
          ),
        ),
      ),
    );
  }
}
