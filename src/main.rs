use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tokio;
use tracing::{error, info, warn};

#[derive(Debug, Deserialize, Serialize)]
struct Config {
    omdb_api_key: String,
    omdb_base_url: String,
    min_rating: f64,
}

#[derive(Debug, Deserialize)]
struct OmdbResponse {
    #[serde(rename = "Title")]
    title: Option<String>,
    #[serde(rename = "Year")]
    year: Option<String>,
    #[serde(rename = "imdbRating")]
    imdb_rating: Option<String>,
    #[serde(rename = "imdbID")]
    imdb_id: Option<String>,
    #[serde(rename = "Response")]
    response: String,
    #[serde(rename = "Error")]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(rename = "Search")]
    search: Option<Vec<SearchResult>>,
    #[serde(rename = "Response")]
    response: String,
    #[serde(rename = "Error")]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchResult {
    #[serde(rename = "Title")]
    title: String,
    #[serde(rename = "Year")]
    year: String,
    #[serde(rename = "imdbID")]
    imdb_id: String,
}

#[derive(Debug)]
struct Movie {
    title: String,
    year: String,
    rating: f64,
    imdb_id: String,
}

#[derive(Debug)]
enum AppError {
    ConfigError(String),
    NetworkError(String),
    ParseError(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::ConfigError(msg) => write!(f, "Config error: {}", msg),
            AppError::NetworkError(msg) => write!(f, "Network error: {}", msg),
            AppError::ParseError(msg) => write!(f, "Parse error: {}", msg),
        }
    }
}

impl std::error::Error for AppError {}

struct MovieFetcher {
    client: reqwest::Client,
    config: Config,
}

impl MovieFetcher {
    fn new(config: Config) -> Self {
        Self {
            client: reqwest::Client::new(),
            config,
        }
    }

    async fn search_movies(&self, query: &str) -> Result<Vec<SearchResult>, AppError> {
        let url = format!(
            "{}?apikey={}&s={}&type=movie",
            self.config.omdb_base_url, self.config.omdb_api_key, query
        );

        info!("Searching for movies with query: {}", query);
        
        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        let search_response: SearchResponse = response
            .json()
            .await
            .map_err(|e| AppError::ParseError(e.to_string()))?;

        if search_response.response == "False" {
            if let Some(error) = search_response.error {
                return Err(AppError::NetworkError(error));
            }
        }

        Ok(search_response.search.unwrap_or_default())
    }

    async fn get_movie_details(&self, imdb_id: &str) -> Result<Option<Movie>, AppError> {
        let url = format!(
            "{}?apikey={}&i={}&plot=short",
            self.config.omdb_base_url, self.config.omdb_api_key, imdb_id
        );

        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        let movie_response: OmdbResponse = response
            .json()
            .await
            .map_err(|e| AppError::ParseError(e.to_string()))?;

        if movie_response.response == "False" {
            if let Some(error) = movie_response.error {
                warn!("Failed to get movie details for {}: {}", imdb_id, error);
            }
            return Ok(None);
        }

        let rating_str = movie_response.imdb_rating.as_deref().unwrap_or("N/A");
        if rating_str == "N/A" {
            return Ok(None);
        }

        let rating: f64 = rating_str
            .parse()
            .map_err(|e| AppError::ParseError(format!("Invalid rating format: {}", e)))?;

        if rating >= self.config.min_rating {
            let movie = Movie {
                title: movie_response.title.unwrap_or_default(),
                year: movie_response.year.unwrap_or_default(),
                rating,
                imdb_id: movie_response.imdb_id.unwrap_or_default(),
            };
            Ok(Some(movie))
        } else {
            Ok(None)
        }
    }

    async fn find_high_rated_movies(&self, queries: &[&str]) -> Result<Vec<Movie>, AppError> {
        let mut high_rated_movies = Vec::new();
        let mut processed_ids = std::collections::HashSet::new();

        for query in queries {
            let search_results = self.search_movies(query).await?;
            
            for result in search_results {
                if processed_ids.contains(&result.imdb_id) {
                    continue;
                }
                processed_ids.insert(result.imdb_id.clone());

                match self.get_movie_details(&result.imdb_id).await {
                    Ok(Some(movie)) => {
                        info!("Found high-rated movie: {} ({}) - Rating: {}", 
                              movie.title, movie.year, movie.rating);
                        high_rated_movies.push(movie);
                    }
                    Ok(None) => {
                        // Movie doesn't meet criteria or has no rating
                    }
                    Err(e) => {
                        error!("Error fetching details for {}: {}", result.imdb_id, e);
                    }
                }

                // Rate limiting
                tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            }
        }

        Ok(high_rated_movies)
    }
}

fn load_config() -> Result<Config, AppError> {
    let config_content = std::fs::read_to_string("config.yaml")
        .map_err(|e| AppError::ConfigError(format!("Failed to read config.yaml: {}", e)))?;
    
    let config: Config = serde_yaml::from_str(&config_content)
        .map_err(|e| AppError::ConfigError(format!("Failed to parse config.yaml: {}", e)))?;
    
    Ok(config)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();
    
    let config = load_config()?;
    let fetcher = MovieFetcher::new(config);
    
    // Search queries for different genres/categories
    let search_queries = [
        "drama", "thriller", "action", "sci-fi", "horror", 
        "comedy", "adventure", "crime", "mystery", "war"
    ];
    
    info!("Starting search for high-rated movies...");
    
    let movies = fetcher.find_high_rated_movies(&search_queries).await
        .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
    
    println!("\n=== High-Rated Movies (Rating >= 8.0) ===\n");
    
    let mut sorted_movies = movies;
    sorted_movies.sort_by(|a, b| b.rating.partial_cmp(&a.rating).unwrap_or(std::cmp::Ordering::Equal));
    
    for movie in sorted_movies {
        println!("🎬 {} ({})", movie.title, movie.year);
        println!("   ⭐ IMDB Rating: {}", movie.rating);
        println!("   🔗 https://www.imdb.com/title/{}/", movie.imdb_id);
        println!();
    }
    
    info!("Search completed successfully");
    Ok(())
}
