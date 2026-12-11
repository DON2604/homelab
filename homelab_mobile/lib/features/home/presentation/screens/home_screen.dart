import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:homelab_mobile/core/constants/api_constants.dart';
import 'package:homelab_mobile/core/theme/app_theme.dart';
import 'package:homelab_mobile/features/documents/presentation/screens/documents_screen.dart';
import 'package:homelab_mobile/features/faces/presentation/screens/faces_screen.dart';
import 'package:homelab_mobile/features/gallery/presentation/providers/media_provider.dart';
import 'package:homelab_mobile/features/gallery/presentation/screens/gallery_screen.dart';
import 'package:homelab_mobile/features/gallery/presentation/widgets/logs_drawer.dart';
import 'package:homelab_mobile/features/gallery/presentation/widgets/waveprogress.dart';
import 'package:homelab_mobile/features/home/presentation/widgets/server_status_indicator.dart';

/// First screen: one folder each for photos, videos and documents.
class HomeScreen extends ConsumerStatefulWidget {
  const HomeScreen({super.key});

  @override
  ConsumerState<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends ConsumerState<HomeScreen> {
  static const _folders = [
    (
      filter: MediaFilter.images,
      icon: Icons.photo_library_rounded,
      color: Color(0xFF7C6FCD),
    ),
    (
      filter: MediaFilter.videos,
      icon: Icons.video_library_rounded,
      color: Color(0xFFE0645C),
    ),
    (
      filter: MediaFilter.documents,
      icon: Icons.description_rounded,
      color: Color(0xFF4A9FE0),
    ),
  ];

  @override
  void initState() {
    super.initState();
    if (!ApiConstants.hasServer) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) changeServer(context, ref);
      });
    }
  }

  void _open(MediaFilter filter) {
    ref.read(mediaFilterProvider.notifier).state = filter;
    Navigator.push<void>(
      context,
      MaterialPageRoute(
        builder: (_) => filter == MediaFilter.documents
            ? const DocumentsScreen()
            : GalleryScreen(filter: filter),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      backgroundColor: AppTheme.background,
      drawer: const LogsDrawer(),
      appBar: AppBar(
        leading: Builder(
          builder: (context) => IconButton(
            icon: const Icon(Icons.menu_rounded),
            tooltip: 'Logs',
            onPressed: () => Scaffold.of(context).openDrawer(),
          ),
        ),
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('Homelab', style: theme.textTheme.titleLarge),
            const ServerStatusIndicator(),
          ],
        ),
        actions: const [_FacesButton(), SizedBox(width: 12)],
      ),
      body: RefreshIndicator(
        color: AppTheme.accent,
        backgroundColor: AppTheme.surface,
        onRefresh: () async {
          ref.invalidate(serverStatusProvider);
          ref.invalidate(folderCountProvider);
        },
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          padding: const EdgeInsets.all(16),
          children: [
            for (final f in _folders)
              _FolderCard(
                filter: f.filter,
                icon: f.icon,
                color: f.color,
                onTap: () => _open(f.filter),
              ),
          ],
        ),
      ),
    );
  }
}

class _FolderCard extends ConsumerWidget {
  const _FolderCard({
    required this.filter,
    required this.icon,
    required this.color,
    required this.onTap,
  });

  final MediaFilter filter;
  final IconData icon;
  final Color color;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final count = ref.watch(folderCountProvider(filter));
    final subtitle = count.when(
      data: (n) => n == 1 ? '1 item' : '$n items',
      loading: () => 'Loading...',
      error: (_, _) => 'Unavailable',
    );

    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: Material(
        color: AppTheme.surface,
        borderRadius: BorderRadius.circular(16),
        child: InkWell(
          borderRadius: BorderRadius.circular(16),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Row(
              children: [
                Container(
                  width: 56,
                  height: 56,
                  decoration: BoxDecoration(
                    color: color.withAlpha(40),
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: Icon(icon, color: color, size: 30),
                ),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(filter.label, style: theme.textTheme.titleMedium),
                      const SizedBox(height: 2),
                      Text(subtitle, style: theme.textTheme.labelSmall),
                    ],
                  ),
                ),
                Icon(Icons.chevron_right_rounded, color: AppTheme.onSurface),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _FacesButton extends StatelessWidget {
  const _FacesButton();

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        SizedBox(
          width: 48,
          height: 48,
          child: GestureDetector(
            onTap: () => Navigator.push<void>(
              context,
              PageRouteBuilder(
                pageBuilder: (_, anim, _) => const FacesScreen(),
                transitionsBuilder: (_, anim, _, child) => FadeTransition(
                  opacity: anim,
                  child: SlideTransition(
                    position:
                        Tween<Offset>(
                          begin: const Offset(0, 0.06),
                          end: Offset.zero,
                        ).animate(
                          CurvedAnimation(parent: anim, curve: Curves.easeOut),
                        ),
                    child: child,
                  ),
                ),
                transitionDuration: const Duration(milliseconds: 350),
              ),
            ),
            child: Stack(
              alignment: Alignment.center,
              children: [
                WavyProgressIndicator(progress: 0.4, color: Colors.purple),
                ClipRRect(
                  borderRadius: BorderRadius.circular(24),
                  child: Image.asset(
                    'assets/coming.gif',
                    width: 40,
                    height: 40,
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(width: 8),
        Text(
          '0%  AI engine',
          style: theme.textTheme.labelMedium?.copyWith(
            color: AppTheme.accent,
            fontWeight: FontWeight.bold,
          ),
        ),
      ],
    );
  }
}
