use std::collections::{HashMap, HashSet};

use rusqlite::params;

use crate::{config::Config, db::Db};

pub const EPS: f32 = 0.3;
pub const MIN_SAMPLES: usize = 2;
pub const NOISE: i64 = -1;

/// DBSCAN with cosine distance (`1 - cos`), equivalent to scikit-learn's
/// `DBSCAN(eps, min_samples, metric="cosine")`, including how labels are
/// numbered and which cluster a shared border point joins.
pub fn dbscan(embeddings: &[Vec<f32>], eps: f32, min_samples: usize) -> Vec<i64> {
    let neighborhoods = neighborhoods(&normalized(embeddings), eps);
    let is_core: Vec<bool> = neighborhoods.iter().map(|n| n.len() >= min_samples).collect();

    let mut labels = vec![NOISE; embeddings.len()];
    let mut next_label = 0;
    let mut stack = Vec::new();
    for start in 0..embeddings.len() {
        if labels[start] != NOISE || !is_core[start] {
            continue;
        }
        let mut i = start;
        loop {
            if labels[i] == NOISE {
                labels[i] = next_label;
                if is_core[i] {
                    stack.extend(neighborhoods[i].iter().copied().filter(|&v| labels[v] == NOISE));
                }
            }
            match stack.pop() {
                Some(next) => i = next,
                None => break,
            }
        }
        next_label += 1;
    }
    labels
}

fn normalized(embeddings: &[Vec<f32>]) -> Vec<Vec<f32>> {
    embeddings
        .iter()
        .map(|e| {
            let norm = e.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                e.iter().map(|v| v / norm).collect()
            } else {
                e.clone()
            }
        })
        .collect()
}

/// For each point, the indices (including itself) within `eps` cosine
/// distance. Rows are computed in parallel since this is O(n^2).
fn neighborhoods(unit: &[Vec<f32>], eps: f32) -> Vec<Vec<usize>> {
    let n = unit.len();
    let threads = std::thread::available_parallelism().map_or(1, |p| p.get()).min(n.max(1));
    let chunk = n.div_ceil(threads.max(1)).max(1);

    let row = |i: usize| -> Vec<usize> {
        (0..n)
            .filter(|&j| {
                if i == j {
                    return true;
                }
                let dot: f32 = unit[i].iter().zip(&unit[j]).map(|(a, b)| a * b).sum();
                (1.0 - dot).clamp(0.0, 2.0) <= eps
            })
            .collect()
    };

    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..n)
            .step_by(chunk)
            .map(|lo| {
                let row = &row;
                scope.spawn(move || (lo..(lo + chunk).min(n)).map(row).collect::<Vec<_>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("neighborhood thread panicked"))
            .collect()
    })
}

/// Re-clusters every stored face embedding and assigns faces to persons,
/// reusing a cluster's previous person where possible and creating
/// "Unknown Person" entries for new clusters.
pub fn update_clusters(db: &Db, config: &Config) -> anyhow::Result<()> {
    tracing::info!("Starting face clustering process...");
    let mut conn = db.open()?;

    let faces: Vec<(i64, String, Option<i64>)> = conn
        .prepare("SELECT id, embedding_path, person_id FROM faces")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if faces.is_empty() {
        tracing::info!("No faces to cluster.");
        return Ok(());
    }

    let mut embeddings = Vec::new();
    let mut valid_faces = Vec::new();
    for (face_id, stored_path, person_id) in faces {
        let path = config.resolve_data_path(&stored_path);
        if !path.exists() {
            continue;
        }
        match super::read_embedding(&path) {
            Ok(embedding) => {
                embeddings.push(embedding);
                valid_faces.push((face_id, person_id));
            }
            Err(err) => tracing::warn!("Skipping unreadable embedding {}: {err:#}", path.display()),
        }
    }
    if embeddings.is_empty() {
        return Ok(());
    }

    let labels = dbscan(&embeddings, EPS, MIN_SAMPLES);

    let tx = conn.transaction()?;
    let mut existing_person_ids: HashSet<i64> = tx
        .prepare("SELECT id FROM persons")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;

    let mut cluster_to_person: HashMap<i64, i64> = HashMap::new();
    for (&label, &(_, old_person_id)) in labels.iter().zip(&valid_faces) {
        if label == NOISE || cluster_to_person.contains_key(&label) {
            continue;
        }
        let person_id = match old_person_id {
            Some(id) if existing_person_ids.contains(&id) => id,
            _ => {
                tx.execute("INSERT INTO persons (name) VALUES (?)", ["Unknown Person"])?;
                let id = tx.last_insert_rowid();
                existing_person_ids.insert(id);
                id
            }
        };
        cluster_to_person.insert(label, person_id);
    }

    {
        let mut update = tx.prepare("UPDATE faces SET person_id = ? WHERE id = ?")?;
        for (&label, &(face_id, _)) in labels.iter().zip(&valid_faces) {
            let person_id = (label != NOISE).then(|| cluster_to_person[&label]);
            update.execute(params![person_id, face_id])?;
        }
    }
    tx.commit()?;

    tracing::info!("Clustering completed successfully.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(base: &[f32], jitter: f32) -> Vec<f32> {
        base.iter()
            .enumerate()
            .map(|(i, v)| v + if i % 2 == 0 { jitter } else { -jitter })
            .collect()
    }

    #[test]
    fn clusters_by_cosine_distance() {
        let a = vec![1.0, 0.0, 0.0, 0.0];
        let b = vec![0.0, 0.0, 1.0, 0.0];
        let points = vec![
            around(&a, 0.05),
            around(&b, 0.05),
            around(&a, -0.05),
            vec![0.0, 1.0, 0.0, -1.0],
            // Same direction as `b`, different magnitude.
            b.iter().map(|v| v * 10.0).collect(),
        ];
        assert_eq!(dbscan(&points, EPS, MIN_SAMPLES), vec![0, 1, 0, NOISE, 1]);
    }

    #[test]
    fn single_point_is_noise() {
        assert_eq!(dbscan(&[vec![1.0, 2.0]], EPS, MIN_SAMPLES), vec![NOISE]);
        assert!(dbscan(&[], EPS, MIN_SAMPLES).is_empty());
    }

    #[test]
    fn separates_groups_by_angle() {
        // eps=0.3 is roughly a 45.6 degree angle between unit vectors.
        let at = |deg: f32| vec![deg.to_radians().cos(), deg.to_radians().sin()];
        let points = vec![at(0.0), at(40.0), at(200.0), at(245.0)];
        assert_eq!(dbscan(&points, EPS, MIN_SAMPLES), vec![0, 0, 1, 1]);
    }
}
